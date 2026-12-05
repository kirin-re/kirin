//! Collects loader data hints: defined data symbols and relocated pointer words.

use kirin_core::data::{DataEvidence, DataSymbol};
use object::{
    Endianness, Object, ObjectSymbol, SymbolKind,
    elf::{self, SHF_ALLOC, SHT_REL, SHT_RELA, SHT_RELR},
    read::elf::{ElfFile, FileHeader, Rel, Rela, SectionHeader},
};

/// Collects data symbols and pointer words from the loader tables of `object`.
///
/// Pointer words come from ELF dynamic relocations or PE base relocations. Formats or
/// machines whose relocations are not read add a note instead.
pub fn collect(object: &object::File, bytes: &[u8], pointer_bytes: u64) -> DataEvidence {
    let mut evidence = DataEvidence {
        symbols: symbols(object),
        ..Default::default()
    };
    let result = match object.format() {
        object::BinaryFormat::Elf if object.is_64() => {
            ElfFile::<elf::FileHeader64<Endianness>>::parse(bytes)
                .map_err(|e| e.to_string())
                .and_then(|file| elf_pointers(&file, pointer_bytes, &mut evidence.pointers))
        }
        object::BinaryFormat::Elf => ElfFile::<elf::FileHeader32<Endianness>>::parse(bytes)
            .map_err(|e| e.to_string())
            .and_then(|file| elf_pointers(&file, pointer_bytes, &mut evidence.pointers)),
        object::BinaryFormat::Pe => pe_pointers(object, bytes, &mut evidence.pointers),
        format => Err(format!(
            "{format:?} pointer fixups are not read; stored pointers are not typed automatically"
        )),
    };

    if let Err(error) = result {
        evidence.notes.push(error);
    }
    evidence.pointers.sort_unstable();
    evidence.pointers.dedup();

    evidence
}

// Returns the defined data symbols, one per address. Where the static and dynamic tables
// disagree, the larger extent wins, and the static spelling is kept at equal size.
fn symbols(object: &object::File) -> Vec<DataSymbol> {
    let mut symbols: Vec<_> = object
        .symbols()
        .chain(object.dynamic_symbols())
        .filter(|symbol| symbol.kind() == SymbolKind::Data && !symbol.is_undefined())
        .filter_map(|symbol| {
            let name = symbol.name().ok().filter(|name| !name.is_empty())?;
            Some(DataSymbol {
                address: symbol.address(),
                size: symbol.size(),
                name: name.to_owned(),
            })
        })
        .collect();
    symbols.sort_by_key(|symbol| (symbol.address, std::cmp::Reverse(symbol.size)));
    symbols.dedup_by_key(|symbol| symbol.address);

    symbols
}

// Returns `Some(true)` if relocation `r_type` leaves an absolute address in its target
// word after loading. Returns `None` for a machine whose relocation types are not known.
fn pointer_type(machine: u16, r_type: u32) -> Option<bool> {
    use object::elf::*;
    let pointer = match machine {
        EM_X86_64 => matches!(
            r_type,
            R_X86_64_RELATIVE
                | R_X86_64_64
                | R_X86_64_GLOB_DAT
                | R_X86_64_JUMP_SLOT
                | R_X86_64_IRELATIVE
        ),
        EM_386 => matches!(
            r_type,
            R_386_RELATIVE | R_386_32 | R_386_GLOB_DAT | R_386_JMP_SLOT | R_386_IRELATIVE
        ),
        EM_AARCH64 => matches!(
            r_type,
            R_AARCH64_RELATIVE
                | R_AARCH64_ABS64
                | R_AARCH64_GLOB_DAT
                | R_AARCH64_JUMP_SLOT
                | R_AARCH64_IRELATIVE
        ),
        EM_ARM => matches!(
            r_type,
            R_ARM_RELATIVE | R_ARM_ABS32 | R_ARM_GLOB_DAT | R_ARM_JUMP_SLOT | R_ARM_IRELATIVE
        ),
        EM_RISCV => matches!(
            r_type,
            R_RISCV_RELATIVE | R_RISCV_64 | R_RISCV_32 | R_RISCV_JUMP_SLOT | R_RISCV_IRELATIVE
        ),
        _ => return None,
    };

    Some(pointer)
}

fn elf_pointers<Elf: FileHeader<Endian = Endianness>>(
    file: &ElfFile<Elf>,
    pointer_bytes: u64,
    pointers: &mut Vec<u64>,
) -> Result<(), String> {
    let endian = file.endian();
    let header = file.elf_header();
    if header.e_type(endian) == elf::ET_REL {
        return Err("Relocatable object relocations are section-relative and are not read".into());
    }
    let machine = header.e_machine(endian);
    let data = file.data();
    let mut unsupported = false;

    for section in file.elf_section_table().iter() {
        if section.sh_flags(endian).into() & u64::from(SHF_ALLOC) == 0 {
            continue;
        }
        let mut push = |offset: u64, r_type: u32| match pointer_type(machine, r_type) {
            Some(true) => pointers.push(offset),
            Some(false) => {}
            None => unsupported = true,
        };

        match section.sh_type(endian) {
            SHT_RELR => {
                // RELR entries are word-sized relative relocations by definition.
                for offset in section
                    .relr(endian, data)
                    .map_err(|e| e.to_string())?
                    .into_iter()
                    .flatten()
                {
                    pointers.push(offset.into());
                }
            }
            SHT_RELA => {
                if let Some((relocations, _)) =
                    section.rela(endian, data).map_err(|e| e.to_string())?
                {
                    for relocation in relocations {
                        push(
                            relocation.r_offset(endian).into(),
                            relocation.r_type(endian, false),
                        );
                    }
                }
            }
            SHT_REL => {
                if let Some((relocations, _)) =
                    section.rel(endian, data).map_err(|e| e.to_string())?
                {
                    for relocation in relocations {
                        push(
                            relocation.r_offset(endian).into(),
                            relocation.r_type(endian),
                        );
                    }
                }
            }
            _ => {}
        }
    }

    // Only naturally aligned words can be read as a single pointer item.
    pointers.retain(|offset| offset % pointer_bytes == 0);
    if unsupported {
        return Err(format!(
            "Dynamic relocations for ELF machine {machine} are not read; stored pointers are not typed automatically"
        ));
    }

    Ok(())
}

fn pe_pointers(object: &object::File, bytes: &[u8], pointers: &mut Vec<u64>) -> Result<(), String> {
    let base = object.relative_address_base();
    let mut read = |directories: object::read::pe::DataDirectories,
                    sections: &object::read::pe::SectionTable| {
        let Some(blocks) = directories
            .relocation_blocks(bytes, sections)
            .map_err(|e| e.to_string())?
        else {
            return Ok(());
        };

        for block in blocks {
            for relocation in block.map_err(|e| e.to_string())? {
                if matches!(
                    relocation.typ,
                    object::pe::IMAGE_REL_BASED_DIR64 | object::pe::IMAGE_REL_BASED_HIGHLOW
                ) {
                    pointers.push(base + u64::from(relocation.virtual_address));
                }
            }
        }
        Ok::<_, String>(())
    };

    if object.is_64() {
        let file = object::read::pe::PeFile64::parse(bytes).map_err(|e| e.to_string())?;
        read(file.data_directories(), &file.section_table())
    } else {
        let file = object::read::pe::PeFile32::parse(bytes).map_err(|e| e.to_string())?;
        read(file.data_directories(), &file.section_table())
    }
}
