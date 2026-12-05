//! A program's debug info as a derived layer: read from its file when it is
//! analysed, stored on the program (`Program::debug`) and composed beneath the
//! user's types by `Knowledge::types`. Editing a type stores the edit as user
//! knowledge over the same identity, so reanalysis never loses it.
//!
//! For C, Kirin's reading is the one the decompiler uses: it decompiles with
//! the engine's own debug-info pass off and is handed the types, signatures
//! and global types (`decompile::debug_annotations`), so there is one type
//! system. Other languages (C++, Rust, Go) carry what Kirin's C model cannot
//! state, so the engine reads their debug info itself and these types are
//! reference only (`DebugInfo::engine_language`).
use super::{c, dwarf};
use kirin_model::{
    program::Program,
    types::{DERIVED_BASE, DebugInfo, Provenance, TypeExpr, TypeId, TypeTable},
};
use std::{collections::HashMap, path::Path};

/// Provenance of debug-info types.
pub const PROVENANCE: &str = "debug info";

/// What `program`'s debug info says, its types numbered from `DERIVED_BASE`.
/// Empty for raw images and files without debug info; an error only when
/// debug info is present but cannot be read.
pub fn layer(program: &Program, source: &Path) -> Result<DebugInfo, String> {
    if program.raw_image.is_some() {
        return Ok(DebugInfo::default());
    }
    let member = program
        .member
        .as_ref()
        .map(|member| member.selector.as_str());
    let options = program.analysis.clone().unwrap_or_default();
    let (declarations, files) = match read(source, member, options.dwarf, options.pdb) {
        Ok(found) => found,
        // No debug sections at all is the common case, not a problem.
        Err(error) if error.contains("no debug info") || error.contains("No debug") => {
            return Ok(DebugInfo::default());
        }
        Err(error) => return Err(error),
    };
    let engine_language = engine_language(&declarations.languages);
    let types = if declarations.count == 0 {
        TypeTable::default()
    } else {
        c::parse_numbered(
            &declarations.text,
            &TypeTable::default(),
            program.layout,
            Provenance::Imported(PROVENANCE.into()),
            TypeId(DERIVED_BASE),
        )
        .map_err(|e| format!("Debug info types could not be read: {e}"))?
        .merged(&TypeTable::default())
    };
    let mut info = DebugInfo {
        types,
        engine_language,
        files,
        ..DebugInfo::default()
    };
    if info.engine_language.is_some() {
        return Ok(info);
    }
    // A relocatable object's addresses are offsets in its own sections:
    // its functions and globals are found by (unique) name instead.
    let by_name = |names: &mut dyn Iterator<Item = (&str, u64)>| {
        let mut found: HashMap<String, Option<u64>> = HashMap::new();
        for (name, address) in names {
            found
                .entry(name.to_owned())
                .and_modify(|seen| {
                    if *seen != Some(address) {
                        *seen = None;
                    }
                })
                .or_insert(Some(address));
        }
        found
    };
    let functions = by_name(&mut program.functions.iter().map(|f| (f.name.as_str(), f.start)));
    let symbols = by_name(
        &mut program
            .evidence
            .symbols
            .iter()
            .map(|s| (s.name.as_str(), s.address)),
    );
    let place = |entity: &dwarf::Entity, names: &HashMap<String, Option<u64>>| {
        if declarations.relocatable {
            names.get(&entity.name).copied().flatten()
        } else {
            Some(entity.address)
        }
    };
    for entity in &declarations.functions {
        let Some(address) = place(entity, &functions) else {
            continue;
        };
        if !entity.name.is_empty() {
            info.names
                .entry(address)
                .or_insert_with(|| entity.name.clone());
        }
        if let Ok((_, TypeExpr::Function(signature))) =
            c::parse_declaration(&entity.declaration, &info.types, program.layout)
        {
            info.functions.entry(address).or_insert(*signature);
        }
        if let Some(cfa) = declarations.cfa
            && !entity.locals.is_empty()
        {
            info.locals.entry(address).or_insert_with(|| {
                entity
                    .locals
                    .iter()
                    .filter_map(|(name, offset, declaration)| {
                        let (_, ty) =
                            c::parse_declaration(declaration, &info.types, program.layout).ok()?;
                        Some(kirin_model::types::DebugLocal {
                            name: name.clone(),
                            offset: cfa + offset,
                            ty,
                        })
                    })
                    .collect()
            });
        }
    }
    for entity in &declarations.globals {
        let Some(address) = place(entity, &symbols) else {
            continue;
        };
        if let Ok((name, ty)) =
            c::parse_declaration(&entity.declaration, &info.types, program.layout)
        {
            info.globals.entry(address).or_insert((name, ty));
        }
    }
    Ok(info)
}

/// Names `program`'s placeholder functions (`sub_…`) after its debug
/// information, unless another function has the name.
pub fn name_functions(program: &mut Program) {
    let debug = program.debug.clone();
    if debug.names.is_empty() {
        return;
    }
    let mut used: std::collections::HashSet<String> =
        program.functions.iter().map(|f| f.name.clone()).collect();
    for function in program.functions.iter_mut() {
        if !kirin_analysis::signatures::is_placeholder(&function.name) {
            continue;
        }
        if let Some(name) = debug.names.get(&function.start)
            && used.insert(name.clone())
        {
            function.name = name.clone();
            function.name_source = kirin_model::program::NameSource::Debug;
        }
    }
}

/// The debug information a program's file offers, which the Analysis
/// options dialog shows only when it applies.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Available {
    /// It has DWARF sections.
    pub dwarf: bool,
    /// It is an ELF without DWARF that names a separate debug file.
    pub dwarf_file: Option<DebugFile>,
    /// It is a PE that names the PDB it was linked with.
    pub pdb: Option<DebugFile>,
}

/// Where a separate debug file is: a PE's PDB ([`super::pdb::locate`]) or
/// an ELF's split DWARF ([`super::separate::locate`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DebugFile {
    Found(std::path::PathBuf),
    /// Not found where it is looked for; `name` is the file name the
    /// program records.
    Missing {
        name: String,
    },
}

/// What debug information `program`, read from `source`, offers. Reads the
/// file; belongs on a worker.
pub fn available(program: &Program, source: &Path) -> Available {
    if program.raw_image.is_some() {
        return Available::default();
    }
    let cancel = kirin_analysis::Cancellation::default();
    let Ok(file) = kirin_analysis::source::open(source, &cancel) else {
        return Available::default();
    };
    let member = program.member.as_ref().map(|m| m.selector.as_str());
    let bytes = match member {
        Some(selector) => match kirin_analysis::archive::member_bytes(&file.bytes, selector) {
            Ok((bytes, _)) => bytes,
            Err(_) => return Available::default(),
        },
        None => file.bytes.clone(),
    };
    let dwarf =
        object::File::parse(&*bytes).is_ok_and(|object| super::separate::has_dwarf(&object));
    // A member's separate debug file is not looked for.
    let dwarf_file = member
        .is_none()
        .then(|| super::separate::locate(&bytes, source))
        .flatten()
        .map(|located| match located {
            super::separate::Located::Found(found) => DebugFile::Found(found.path),
            super::separate::Located::Missing(name) => DebugFile::Missing { name },
        });
    // A member's PDB is not read (see `read`).
    let pdb = member
        .is_none()
        .then(|| super::pdb::record(&bytes))
        .flatten()
        .map(|record| match super::pdb::locate(&bytes, source) {
            Some((path, _)) => DebugFile::Found(path),
            None => DebugFile::Missing {
                name: record
                    .path
                    .rsplit(['\\', '/'])
                    .next()
                    .unwrap_or_default()
                    .to_owned(),
            },
        });
    Available {
        dwarf,
        dwarf_file,
        pdb,
    }
}

/// Makes `file`, chosen by the user, the separate debug file `source`'s
/// analysis reads, once it is checked to match
/// ([`super::separate::choose`]).
pub fn choose_debug_file(source: &Path, file: &Path) -> Result<(), String> {
    let cancel = kirin_analysis::Cancellation::default();
    let program = kirin_analysis::source::open(source, &cancel).map_err(|e| e.to_string())?;
    super::separate::choose(&program.bytes, file)
}

/// Makes `pdb`, chosen by the user, the PDB `source`'s analysis reads,
/// once it is checked to match ([`super::pdb::choose`]).
pub fn choose_pdb(source: &Path, pdb: &Path) -> Result<(), String> {
    let cancel = kirin_analysis::Cancellation::default();
    let file = kirin_analysis::source::open(source, &cancel).map_err(|e| e.to_string())?;
    super::pdb::choose(&file.bytes, pdb)
}

/// What debug info the program in `source` (its archive member `member`)
/// carries, as C: its DWARF, else, for a PE, the PDB it was linked with
/// (found beside it or embedded in an open project), with that file's
/// identity. Reads files; belongs on a worker. Without debug info the error
/// says "no debug info".
pub fn declarations(
    source: &Path,
    member: Option<&str>,
) -> Result<(dwarf::Declarations, Vec<String>), String> {
    read(source, member, true, true)
}

/// As `declarations`, reading only the formats the analysis options allow.
fn read(
    source: &Path,
    member: Option<&str>,
    dwarf: bool,
    pdb: bool,
) -> Result<(dwarf::Declarations, Vec<String>), String> {
    let error = if dwarf {
        let own = match member {
            Some(_) => dwarf::from_source(source, member).map(|d| (d, Vec::new())),
            None => own_dwarf(source),
        };
        match own {
            Ok(found) => return Ok(found),
            Err(error) if member.is_none() && error.contains("no debug info") => {
                match separate_dwarf(source)? {
                    Some(found) => return Ok(found),
                    None => error,
                }
            }
            Err(error) => return Err(error),
        }
    } else {
        "No debug info read: DWARF is off in the analysis options".to_owned()
    };
    if !pdb || member.is_some() {
        return Err(error);
    }
    let cancel = kirin_analysis::Cancellation::default();
    let object = kirin_analysis::source::open(source, &cancel).map_err(|e| e.to_string())?;
    let Some(record) = super::pdb::record(&object.bytes) else {
        return Err(error);
    };
    let Some((path, bytes)) = super::pdb::locate(&object.bytes, source) else {
        let name = record
            .path
            .rsplit(['\\', '/'])
            .next()
            .unwrap_or_default()
            .to_owned();
        return Err(format!(
            "This program has no debug info here: its PDB ({name}) was not found beside it"
        ));
    };
    let declarations = super::pdb::declarations(&object.bytes, &bytes)?;
    let identity = kirin_analysis::source::identity(&path, &cancel).map_err(|e| e.to_string())?;
    kirin_analysis::source::register(&identity, &path);
    Ok((declarations, vec![identity]))
}

/// The DWARF in `source` itself, with its dwz supplementary file when it
/// names one (and that file's identity).
fn own_dwarf(source: &Path) -> Result<(dwarf::Declarations, Vec<String>), String> {
    let cancel = kirin_analysis::Cancellation::default();
    let object = kirin_analysis::source::open(source, &cancel).map_err(|e| e.to_string())?;
    let sup = super::separate::supplementary(
        &object.bytes,
        source,
        &[std::path::PathBuf::from(super::separate::ROOT)],
    )
    .map_err(|name| {
        format!(
            "This program's debug info refers to a supplementary file ({name}) that was not found"
        )
    })?;
    let declarations =
        dwarf::declarations_with(&object.bytes, sup.as_ref().map(|(_, bytes)| &bytes[..]))?;
    let mut files = Vec::new();
    if let Some((path, _)) = &sup {
        let identity =
            kirin_analysis::source::identity(path, &cancel).map_err(|e| e.to_string())?;
        kirin_analysis::source::register(&identity, path);
        files.push(identity);
    }
    Ok((declarations, files))
}

/// The DWARF of `source`'s separate debug file (and its supplementary
/// file), with their identities; `None` when it names none. One named but
/// not found is "no debug info here", as a PDB not found is.
fn separate_dwarf(source: &Path) -> Result<Option<(dwarf::Declarations, Vec<String>)>, String> {
    let cancel = kirin_analysis::Cancellation::default();
    let object = kirin_analysis::source::open(source, &cancel).map_err(|e| e.to_string())?;
    let found = match super::separate::locate(&object.bytes, source) {
        None => return Ok(None),
        Some(super::separate::Located::Missing(name)) => {
            return Err(format!(
                "This program has no debug info here: its separate debug file ({name}) was not found"
            ));
        }
        Some(super::separate::Located::Found(found)) => found,
    };
    let declarations = dwarf::declarations_with(
        &found.bytes,
        found.sup.as_ref().map(|(_, bytes)| &bytes[..]),
    )?;
    let mut files = Vec::new();
    for path in std::iter::once(&found.path).chain(found.sup.as_ref().map(|(path, _)| path)) {
        let identity =
            kirin_analysis::source::identity(path, &cancel).map_err(|e| e.to_string())?;
        kirin_analysis::source::register(&identity, path);
        files.push(identity);
    }
    Ok(Some((declarations, files)))
}

/// The first language among `languages` (`DW_LANG_…`) that is not C or
/// assembly, as people name it.
fn engine_language(languages: &[String]) -> Option<String> {
    languages.iter().find_map(|language| {
        let name = language.strip_prefix("DW_LANG_").unwrap_or(language);
        let c =
            name == "C" || (name.starts_with('C') && name[1..].chars().all(|c| c.is_ascii_digit()));
        if c || name.contains("Assembl") {
            return None;
        }
        Some(match name {
            n if n.starts_with("C_plus_plus") => "C++".to_owned(),
            "ObjC" => "Objective-C".to_owned(),
            "ObjC_plus_plus" => "Objective-C++".to_owned(),
            n => n.replace('_', " "),
        })
    })
}

#[cfg(test)]
mod tests {
    #[core::prelude::v1::test]
    fn c_and_assembly_are_kirins_and_the_rest_the_engines() {
        let of = |names: &[&str]| {
            super::engine_language(&names.iter().map(|n| n.to_string()).collect::<Vec<_>>())
        };
        assert_eq!(
            of(&["DW_LANG_C99", "DW_LANG_C11", "DW_LANG_Mips_Assembler"]),
            None
        );
        assert_eq!(of(&["DW_LANG_C89", "DW_LANG_C"]), None);
        assert_eq!(
            of(&["DW_LANG_C99", "DW_LANG_C_plus_plus_14"]).as_deref(),
            Some("C++")
        );
        assert_eq!(of(&["DW_LANG_Rust"]).as_deref(), Some("Rust"));
        assert_eq!(of(&["DW_LANG_Go"]).as_deref(), Some("Go"));
        assert_eq!(of(&[]), None);
    }
}
