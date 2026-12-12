//! Imports and exports of a program.
//!
//! The loader reads imports and exports from container metadata.

use kirin_core::linkage::{Export, Import, Linkage, SymbolKind};
use kirin_core::note::Note;
use object::{
    LittleEndian as LE, Object, ObjectSection, ObjectSymbol, ObjectSymbolTable, RelocationTarget,
    read::{
        ReadRef,
        macho::{MachHeader, MachOFile, Section as _},
        pe::{self, ImageNtHeaders, PeFile},
    },
};
use std::collections::HashMap;

/// Reads the imports and exports of `object`.
///
/// If a table cannot be read, a note is added to the result instead of returning an error.
pub fn collect(object: &object::File) -> Linkage {
    let mut linkage = Linkage::default();
    let imports = match object {
        object::File::Pe32(file) => pe_imports(file),
        object::File::Pe64(file) => pe_imports(file),
        object::File::Elf32(_) | object::File::Elf64(_) => elf_imports(object),
        object::File::MachO32(file) => macho_imports(file),
        object::File::MachO64(file) => macho_imports(file),
        _ => other_imports(object),
    };

    match imports {
        Ok(imports) => linkage.imports = imports,
        Err(error) => linkage.notes.push(Note::ImportsUnreadable {
            reason: error.to_string(),
        }),
    }

    match exports(object) {
        Ok(exports) => linkage.exports = exports,
        Err(error) => linkage.notes.push(Note::ExportsUnreadable {
            reason: error.to_string(),
        }),
    }

    linkage
}

fn kind<'data>(symbol: &impl ObjectSymbol<'data>) -> SymbolKind {
    match symbol.kind() {
        object::SymbolKind::Text => SymbolKind::Function,
        object::SymbolKind::Data | object::SymbolKind::Tls => SymbolKind::Data,
        _ => SymbolKind::Unknown,
    }
}

// Returns the undefined dynamic symbols. The library name comes from symbol versioning
// (`verneed`). The slot comes from the dynamic relocation that fills it.
fn elf_imports(object: &object::File) -> object::Result<Vec<Import>> {
    let libraries: HashMap<String, String> = object
        .imports()?
        .into_iter()
        .filter(|import| !import.library().is_empty())
        .map(|import| {
            (
                String::from_utf8_lossy(import.name()).into_owned(),
                String::from_utf8_lossy(import.library()).into_owned(),
            )
        })
        .collect();

    let Some(table) = object.dynamic_symbol_table() else {
        return Ok(Vec::new());
    };
    let mut slots = HashMap::new();

    for (offset, relocation) in object.dynamic_relocations().into_iter().flatten() {
        if let RelocationTarget::Symbol(index) = relocation.target() {
            // The first relocation is the slot of the import itself. Later relocations are
            // copies, such as a GOT entry for a function that is also called through the PLT.
            slots.entry(index).or_insert(offset);
        }
    }
    Ok(table
        .symbols()
        .filter(|symbol| symbol.is_undefined())
        .filter_map(|symbol| {
            let name = symbol.name().ok().filter(|name| !name.is_empty())?;
            Some(Import {
                name: name.to_owned(),
                library: libraries.get(name).cloned(),
                kind: kind(&symbol),
                slot: slots.get(&symbol.index()).copied(),
                stub: None,
                demangled: None,
                address: None,
            })
        })
        .collect())
}

// Returns one import for each thunk of every import descriptor. An import is either named or by
// ordinal. The slot is the entry of the import address table that the loader fills.
fn pe_imports<'data, Pe: ImageNtHeaders, R: ReadRef<'data>>(
    file: &PeFile<'data, Pe, R>,
) -> object::Result<Vec<Import>> {
    let mut imports = Vec::new();
    let Some(table) = file.import_table()? else {
        return Ok(imports);
    };
    let base = file.relative_address_base();
    let mut descriptors = table.descriptors()?;

    while let Some(descriptor) = descriptors.next()? {
        let library = String::from_utf8_lossy(table.name(descriptor.name.get(LE))?).into_owned();
        let first = descriptor.first_thunk.get(LE);

        // The lookup table still contains the import names after the loader binds the IAT. It is
        // therefore read first when present.
        let lookup = match descriptor.original_first_thunk.get(LE) {
            0 => first,
            lookup => lookup,
        };
        let mut thunks = table.thunks(lookup)?;
        let mut position = 0u64;

        while let Some(thunk) = thunks.next::<Pe>()? {
            let name = match table.import::<Pe>(thunk)? {
                pe::Import::Ordinal(ordinal) => format!("#{ordinal}"),
                pe::Import::Name(_, name) => String::from_utf8_lossy(name).into_owned(),
            };
            let width = std::mem::size_of::<Pe::ImageThunkData>() as u64;
            imports.push(Import {
                name,
                library: Some(library.clone()),
                kind: SymbolKind::Unknown,
                slot: Some(base + u64::from(first) + position * width),
                stub: None,
                demangled: None,
                address: None,
            });
            position += 1;
        }
    }
    delay_imports(file, &mut imports)?;

    Ok(imports)
}

// Adds the delay-loaded imports. Their slot is the IAT entry that the delay-load helper fills on
// the first call.
//
// Only RVA-based descriptors are read. A descriptor with attribute bit 0 clear uses virtual
// addresses (the VC6 form), so it is skipped.
fn delay_imports<'data, Pe: ImageNtHeaders, R: ReadRef<'data>>(
    file: &PeFile<'data, Pe, R>,
    imports: &mut Vec<Import>,
) -> object::Result<()> {
    let Some(table) = file
        .data_directories()
        .delay_load_import_table(file.data(), &file.section_table())?
    else {
        return Ok(());
    };
    let base = file.relative_address_base();
    let width = std::mem::size_of::<Pe::ImageThunkData>() as u64;
    let mut descriptors = table.descriptors()?;

    while let Some(descriptor) = descriptors.next()? {
        if descriptor.attributes.get(LE) & 1 == 0 {
            continue;
        }
        let library =
            String::from_utf8_lossy(table.name(descriptor.dll_name_rva.get(LE))?).into_owned();
        let slots = descriptor.import_address_table_rva.get(LE);
        let mut thunks = table.thunks(descriptor.import_name_table_rva.get(LE))?;
        let mut position = 0u64;

        while let Some(thunk) = thunks.next::<Pe>()? {
            let name = match table.import::<Pe>(thunk)? {
                pe::Import::Ordinal(ordinal) => format!("#{ordinal}"),
                pe::Import::Name(_, name) => String::from_utf8_lossy(name).into_owned(),
            };
            imports.push(Import {
                name,
                library: Some(library.clone()),
                kind: SymbolKind::Unknown,
                slot: Some(base + u64::from(slots) + position * width),
                stub: None,
                demangled: None,
                address: None,
            });
            position += 1;
        }
    }

    Ok(())
}

// Returns the Mach-O imports with their slots (`__got`, `__la_symbol_ptr`) and stubs
// (`__stubs`). Each entry of those sections is matched to its symbol through the indirect
// symbol table. This works whether the image binds with chained fixups or with bind opcodes.
fn macho_imports<'data, Mach: MachHeader, R: ReadRef<'data>>(
    file: &MachOFile<'data, Mach, R>,
) -> object::Result<Vec<Import>> {
    use object::macho;
    let mut imports = other_imports(file)?;
    let endian = file.endian();
    let mut indirect = None;
    let mut commands = file.macho_load_commands()?;

    while let Some(command) = commands.next()? {
        if let Some(dysymtab) = command.dysymtab()? {
            indirect = Some(dysymtab.indirect_symbols(endian, file.data())?);
        }
    }
    let Some(indirect) = indirect else {
        return Ok(imports);
    };
    let mut by_name: HashMap<String, usize> = HashMap::new();

    for (index, import) in imports.iter().enumerate() {
        by_name.entry(import.name.clone()).or_insert(index);
    }
    let pointer = if file.is_64() { 8 } else { 4 };

    for section in file.sections() {
        let header = section.macho_section();
        let stub = match header.flags(endian) & macho::SECTION_TYPE {
            macho::S_NON_LAZY_SYMBOL_POINTERS | macho::S_LAZY_SYMBOL_POINTERS => false,
            macho::S_SYMBOL_STUBS => true,
            _ => continue,
        };
        let stride = if stub {
            u64::from(header.reserved2(endian))
        } else {
            pointer
        };

        if stride == 0 {
            continue;
        }
        let first = header.reserved1(endian) as usize;

        for entry in 0..section.size() / stride {
            let Some(symbol) = indirect.get(first + entry as usize) else {
                break;
            };
            let symbol = symbol.get(endian);
            if symbol & (macho::INDIRECT_SYMBOL_LOCAL | macho::INDIRECT_SYMBOL_ABS) != 0 {
                continue;
            }

            let Ok(symbol) = file.symbol_by_index(object::SymbolIndex(symbol as usize)) else {
                continue;
            };
            let Some(name) = symbol
                .is_undefined()
                .then(|| symbol.name().ok())
                .flatten()
                .filter(|name| !name.is_empty())
            else {
                continue;
            };
            let index = *by_name.entry(name.to_owned()).or_insert_with(|| {
                imports.push(Import {
                    name: name.to_owned(),
                    library: None,
                    kind: SymbolKind::Unknown,
                    slot: None,
                    stub: None,
                    demangled: None,
                    address: None,
                });
                imports.len() - 1
            });
            let import = &mut imports[index];
            let address = section.address() + entry * stride;

            if stub {
                import.stub.get_or_insert(address);
                import.kind = SymbolKind::Function;
            } else {
                import.slot.get_or_insert(address);
            }
        }
    }

    Ok(imports)
}

// Returns the imports of other formats. Only their names and libraries are read.
fn other_imports<'data>(object: &impl Object<'data>) -> object::Result<Vec<Import>> {
    Ok(object
        .imports()?
        .into_iter()
        .map(|import| Import {
            name: String::from_utf8_lossy(import.name()).into_owned(),
            library: Some(String::from_utf8_lossy(import.library()).into_owned())
                .filter(|library| !library.is_empty()),
            kind: SymbolKind::Unknown,
            slot: None,
            stub: None,
            demangled: None,
            address: None,
        })
        .collect())
}

fn exports(object: &object::File) -> object::Result<Vec<Export>> {
    // Symbol kinds are read from the symbol tables of formats that have them.
    let kinds: HashMap<(u64, String), SymbolKind> = object
        .dynamic_symbols()
        .chain(object.symbols())
        .filter(|symbol| symbol.is_definition())
        .filter_map(|symbol| {
            Some((
                (symbol.address(), symbol.name().ok()?.to_owned()),
                kind(&symbol),
            ))
        })
        .collect();
    let thumb = matches!(object.architecture(), object::Architecture::Arm);
    let mut exports: Vec<Export> = object
        .exports()?
        .into_iter()
        .map(|export| {
            let name = String::from_utf8_lossy(export.name()).into_owned();
            let kind = kinds
                .get(&(export.address(), name.clone()))
                .copied()
                .unwrap_or_default();
            // A Thumb function address has its mode in bit 0.
            let address = if thumb && kind == SymbolKind::Function {
                export.address() & !1
            } else {
                export.address()
            };
            Export {
                name,
                address,
                kind,
                demangled: None,
            }
        })
        .filter(|export| !export.name.is_empty())
        .collect();
    exports.sort_by(|a, b| (a.address, &a.name).cmp(&(b.address, &b.name)));
    exports.dedup_by(|a, b| a.address == b.address && a.name == b.name);

    Ok(exports)
}
