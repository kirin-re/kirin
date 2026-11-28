//! Imports and exports, read from the container's loader metadata.
use kirin_domain::linkage::{Export, Import, Linkage, SymbolKind};
use object::{
    LittleEndian as LE, Object, ObjectSymbol, ObjectSymbolTable, RelocationTarget,
    read::{
        ReadRef,
        pe::{self, ImageNtHeaders, PeFile},
    },
};
use std::collections::HashMap;

pub fn collect(object: &object::File) -> Linkage {
    let mut linkage = Linkage::default();
    let imports = match object {
        object::File::Pe32(file) => pe_imports(file),
        object::File::Pe64(file) => pe_imports(file),
        object::File::Elf32(_) | object::File::Elf64(_) => elf_imports(object),
        _ => other_imports(object),
    };
    match imports {
        Ok(imports) => linkage.imports = imports,
        Err(error) => linkage
            .notes
            .push(format!("Imports could not be read: {error}")),
    }
    match exports(object) {
        Ok(exports) => linkage.exports = exports,
        Err(error) => linkage
            .notes
            .push(format!("Exports could not be read: {error}")),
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

/// Undefined dynamic symbols. The library comes from symbol versioning
/// (`verneed`), and the slot from the dynamic relocation that fills it.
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
            // The first relocation is the import's own slot; later ones are
            // copies (a GOT entry for a function also called through PLT).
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
                address: None,
            })
        })
        .collect())
}

/// Each import descriptor's named or ordinal thunks; the slot is the
/// import address table entry the loader fills.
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
        // The lookup table keeps names even when the IAT is bound.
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
                address: None,
            });
            position += 1;
        }
    }
    delay_imports(file, &mut imports)?;
    Ok(imports)
}

/// Delay-loaded imports: the IAT slot a helper fills on first call. Only the
/// RVA-based descriptors every current linker writes; the old VC6 form
/// (attribute bit 0 clear) holds virtual addresses and is skipped.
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
                address: None,
            });
            position += 1;
        }
    }
    Ok(())
}

/// Mach-O and other formats: names and libraries only.
fn other_imports(object: &object::File) -> object::Result<Vec<Import>> {
    Ok(object
        .imports()?
        .into_iter()
        .map(|import| Import {
            name: String::from_utf8_lossy(import.name()).into_owned(),
            library: Some(String::from_utf8_lossy(import.library()).into_owned())
                .filter(|library| !library.is_empty()),
            kind: SymbolKind::Unknown,
            slot: None,
            address: None,
        })
        .collect())
}

fn exports(object: &object::File) -> object::Result<Vec<Export>> {
    // Kinds from the symbol tables, where the format has them.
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
            // A Thumb function's address carries the mode in bit 0.
            let address = if thumb && kind == SymbolKind::Function {
                export.address() & !1
            } else {
                export.address()
            };
            Export {
                name,
                address,
                kind,
            }
        })
        .filter(|export| !export.name.is_empty())
        .collect();
    exports.sort_by(|a, b| (a.address, &a.name).cmp(&(b.address, &b.name)));
    exports.dedup_by(|a, b| a.address == b.address && a.name == b.name);
    Ok(exports)
}
