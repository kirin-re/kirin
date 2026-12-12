//! Loading of relocatable objects (ELF `.o` and COFF `.obj`).
//!
//! Relocatable objects are loaded either standalone or as members of a static library.
//!
//! A relocatable object has no addresses of its own. When the engine loads the object, it places
//! the sections and any external symbols that the relocations reference. The engine reports those
//! addresses in an `ObjectLayout` in its load facts. Kirin then reads the sections, symbols, and
//! bytes from the file at those addresses. The relocations that the engine applied are reported as
//! load fixups (`load::fixups`).
//!
//! Only ELF and COFF objects are read.

use crate::{Error, Result};
use kirin_core::{
    bytes::Bytes,
    data::{DataEvidence, DataSymbol},
    linkage::{Export, Import, Linkage, SymbolKind},
    program::{MemoryBlock, ObjectSection, Program, Region},
};
use kirin_engine_protocol::ObjectLayout;
use object::{Object, ObjectSection as _, ObjectSymbol, SectionFlags, SectionIndex, SymbolSection};
use sha2::{Digest, Sha256};
use std::path::Path;

pub(crate) fn is_relocatable(object: &object::File) -> bool {
    object.kind() == object::ObjectKind::Relocatable
}

/// Checks that Kirin can read the relocatable `object`.
///
/// # Errors
///
/// Returns `Error::Unsupported` for formats other than ELF and COFF.
pub(crate) fn check_format(object: &object::File) -> Result<()> {
    match object.format() {
        object::BinaryFormat::Elf | object::BinaryFormat::Coff => Ok(()),
        format => Err(Error::Unsupported(format!(
            "{format:?} object files are not supported yet; ELF and COFF objects load"
        ))),
    }
}

/// Returns the start address of the section with object index `index`.
///
/// Returns `None` if the engine did not place the section.
pub(crate) fn start_of(sections: &[ObjectSection], index: usize) -> Option<u64> {
    sections
        .iter()
        .find(|section| section.index == index)
        .map(|section| section.start)
}

/// Reads the relocatable `object` at the addresses of `layout` into a program without analysis.
///
/// The memory contains the file bytes, before any relocation is applied. `offset` is where
/// `bytes` starts in the source file. Only an archive member has a nonzero offset.
///
/// # Errors
///
/// Returns `Error::Unsupported` if the engine placed no sections, or if a placed section is
/// compressed or lies outside the object.
pub(crate) fn program(
    path: &Path,
    bytes: &Bytes,
    offset: u64,
    object: &object::File,
    layout: &ObjectLayout,
) -> Result<Program> {
    if layout.sections.is_empty() {
        return Err(Error::Unsupported(
            "This object file has no allocated sections".into(),
        ));
    }
    let (regions, memory) = sections(object, bytes, offset, &layout.sections)?;
    let (evidence, linkage) = symbols(object, layout);
    let entry = regions
        .iter()
        .find(|region| region.executable)
        .unwrap_or(&regions[0])
        .start;
    let mut program = Program {
        object_sections: layout.sections.clone(),
        position_independent: false,
        labels: Default::default(),
        analysis: None,
        library_functions: Default::default(),
        identified: Default::default(),
        user_labels: Default::default(),
        peripheral_registers: Default::default(),
        seeds: Default::default(),
        inner_entries: Default::default(),
        types: Default::default(),
        debug: Default::default(),
        raw_image: None,
        member: None,
        image: format!("sha256:{:x}", Sha256::digest(&**bytes)),
        name: path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
        address_space: "ram".into(),
        architecture: format!("{:?}", object.architecture()),
        entry,
        language: None,
        layout: kirin_core::data::DataLayout {
            pointer_bytes: if object.is_64() { 8 } else { 4 },
            big_endian: !object.is_little_endian(),
        },
        revision: 1,
        analysis_exclusions: vec![],
        regions,
        overlays: vec![],
        memory,
        load_fixups: vec![],
        evidence,
        linkage,
        functions: vec![].into(),
        instructions: Default::default(),
        references: Default::default(),
        data: Default::default(),
    };

    // External symbols have addresses but no bytes. Adding a region over those addresses lets a
    // reference to an external symbol fall inside a region (Ghidra's EXTERNAL block does the
    // same).
    if let Some(range) = &layout.external_range {
        program.regions.push(Region {
            name: "External symbols".into(),
            start: range.start,
            length: range.end - range.start,
            readable: false,
            writable: false,
            executable: false,
        });
    }
    program.check().map_err(|e| Error::Unsupported(e.into()))?;
    Ok(program)
}

// Returns `(writable, executable)` for a section of an ELF or COFF object.
fn permissions(section: &object::Section) -> (bool, bool) {
    match section.flags() {
        SectionFlags::Elf { sh_flags } => {
            let flag = |bit: u32| sh_flags & u64::from(bit) != 0;
            (
                flag(object::elf::SHF_WRITE),
                flag(object::elf::SHF_EXECINSTR),
            )
        }
        SectionFlags::Coff { characteristics } => {
            use object::pe::*;
            let flag = |bit: u32| characteristics & bit != 0;
            (
                flag(IMAGE_SCN_MEM_WRITE),
                flag(IMAGE_SCN_MEM_EXECUTE | IMAGE_SCN_CNT_CODE),
            )
        }
        flags => unreachable!("check_format admits only ELF and COFF objects, not {flags:?}"),
    }
}

// Returns the region and memory of each placed section.
fn sections(
    object: &object::File,
    bytes: &Bytes,
    offset: u64,
    placed: &[ObjectSection],
) -> Result<(Vec<Region>, Vec<MemoryBlock>)> {
    let mut regions = Vec::new();
    let mut memory = Vec::new();

    for placed in placed {
        let section = object
            .section_by_index(SectionIndex(placed.index))
            .map_err(|e| Error::Unsupported(e.to_string()))?;
        if matches!(section.flags(), SectionFlags::Elf { sh_flags } if sh_flags & u64::from(object::elf::SHF_COMPRESSED) != 0)
        {
            return Err(Error::Unsupported(
                "Compressed allocated ELF sections are not supported".into(),
            ));
        }
        let (writable, executable) = permissions(&section);
        let name = section
            .name()
            .ok()
            .filter(|name| !name.is_empty())
            .map_or_else(|| format!("Section {}", placed.index), str::to_owned);
        regions.push(Region {
            name,
            start: placed.start,
            length: placed.length,
            readable: true,
            writable,
            executable,
        });

        // NOBITS sections such as `.bss` read as zero and have no file bytes. Other sections use
        // at most `placed.length` bytes of the file.
        let (file_offset, file_size) = match section.kind() {
            object::SectionKind::UninitializedData | object::SectionKind::UninitializedTls => {
                (0, 0)
            }
            _ => section.file_range().unwrap_or((0, 0)),
        };
        let window = usize::try_from(file_offset)
            .ok()
            .zip(usize::try_from(file_size.min(placed.length)).ok())
            .and_then(|(start, size)| bytes.slice(start..start.checked_add(size)?))
            .ok_or_else(|| Error::Unsupported("Section bytes lie outside the object".into()))?;
        memory.push(MemoryBlock {
            start: placed.start,
            length: placed.length,
            file_offset: offset + file_offset,
            source: None,
            bytes: window,
        });
    }
    Ok((regions, memory))
}

// Returns the data symbols and linkage of `object` at the addresses of `layout`.
//
// The address of an import is the one the engine placed for its external symbol. An import
// that no relocation references has no address.
fn symbols(object: &object::File, layout: &ObjectLayout) -> (DataEvidence, Linkage) {
    let thumb = object.architecture() == object::Architecture::Arm;
    let address = |symbol: &object::Symbol| {
        let SymbolSection::Section(index) = symbol.section() else {
            return None;
        };
        let value = if thumb && symbol.kind() == object::SymbolKind::Text {
            symbol.address() & !1
        } else {
            symbol.address()
        };
        start_of(&layout.sections, index.0)?.checked_add(value)
    };
    let externals: std::collections::HashMap<usize, u64> =
        layout.externals.iter().copied().collect();
    let mut evidence = DataEvidence::default();
    let mut linkage = Linkage::default();

    for symbol in object.symbols() {
        let Ok(name) = symbol.name() else { continue };
        if name.is_empty()
            || symbol.kind() == object::SymbolKind::Section
            || symbol.kind() == object::SymbolKind::File
        {
            continue;
        }
        let kind = match symbol.kind() {
            object::SymbolKind::Text => SymbolKind::Function,
            object::SymbolKind::Data | object::SymbolKind::Tls => SymbolKind::Data,
            _ => SymbolKind::Unknown,
        };

        if symbol.is_undefined() {
            if symbol.is_global() || symbol.is_weak() {
                linkage.imports.push(Import {
                    name: name.to_owned(),
                    library: None,
                    kind,
                    slot: None,
                    stub: None,
                    demangled: None,
                    address: externals.get(&symbol.index().0).copied(),
                });
            }
            continue;
        }

        let Some(at) = address(&symbol) else { continue };

        if kind == SymbolKind::Data {
            evidence.symbols.push(DataSymbol {
                address: at,
                size: symbol.size(),
                name: name.to_owned(),
            });
        }

        if symbol.is_global() {
            linkage.exports.push(Export {
                name: name.to_owned(),
                address: at,
                kind,
                demangled: None,
            });
        }
    }
    evidence.symbols.sort_by_key(|symbol| symbol.address);
    linkage
        .exports
        .sort_by(|a, b| a.address.cmp(&b.address).then_with(|| a.name.cmp(&b.name)));

    (evidence, linkage)
}
