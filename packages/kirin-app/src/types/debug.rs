//! Debug info of a program as a derived type layer.
//!
//! The layer is read from the program file during analysis and stored on the program as
//! `Program::debug`. `Knowledge::types` composes it beneath the user types. An edit to a debug-info
//! type is stored as user knowledge over the same identity, so reanalysis keeps it.
//!
//! For C, the decompiler uses the types read here. When Kirin supplies them, the engine's own DWARF
//! reader is turned off. The engine receives these types, signatures, and globals through
//! `decompile::annotations`. That leaves a single type system. The debug info of languages such as
//! C++, Rust, and Go contains things that Kirin's C model cannot express. For those, the engine
//! reads the debug info itself, and these types are for reference only (see
//! `DebugInfo::engine_language`).

use super::c;
use crate::analysis::messages::error_text;
use kirin_analysis::debug_info::{dwarf, pdb, separate};
use kirin_core::{
    program::Program,
    types::{DERIVED_BASE, DebugInfo, Provenance, TypeExpr, TypeId, TypeTable},
};
use std::{collections::HashMap, path::Path};

/// Provenance label for types read from debug info.
pub const PROVENANCE: &str = "debug info";

/// Reads the debug info of `program` from `source` into a [`DebugInfo`] layer.
///
/// The types are numbered from `DERIVED_BASE`.
///
/// The layer is empty for raw images and for files without debug info. For a language that the
/// engine reads itself, only the types and file identities are filled in.
///
/// # Errors
///
/// Returns an error only when debug info is present but cannot be read.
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
        // A file without debug sections is common and is not an error. The layer stays empty.
        Err(Unread::Absent(_)) => return Ok(DebugInfo::default()),
        Err(Unread::Failed(error)) => return Err(error),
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
        .map_err(|e| tr!("debug-types-unreadable", error = e.to_string()))?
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

    // Addresses in a relocatable object are offsets into its own sections. Its functions and
    // globals are therefore matched by name. A name that appears at more than one address is not
    // matched.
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

    let scope = c::Scope::new(&info.types, program.layout);

    for entity in &declarations.functions {
        let Some(address) = place(entity, &functions) else {
            continue;
        };
        if !entity.name.is_empty() {
            info.names
                .entry(address)
                .or_insert_with(|| entity.name.clone());
        }
        if let Ok((_, TypeExpr::Function(signature))) = scope.declaration(&entity.declaration) {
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
                        let (_, ty) = scope.declaration(declaration).ok()?;
                        Some(kirin_core::types::DebugLocal {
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
        if let Ok((name, ty)) = scope.declaration(&entity.declaration) {
            info.globals.entry(address).or_insert((name, ty));
        }
    }

    Ok(info)
}

/// Renames the placeholder functions (`sub_…`) of `program` to their debug-info names.
///
/// A function keeps its placeholder name when another function already has the debug name.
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
            function.name_source = kirin_core::program::NameSource::Debug;
        }
    }
}

/// Debug information that is available to the analysis of a program file.
///
/// The Analysis options dialog shows each choice only when it applies.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Available {
    /// If true, the file has DWARF sections of its own.
    pub dwarf: bool,

    /// Result of the search for the separate DWARF file of an ELF program without DWARF of its own.
    pub dwarf_file: Option<DebugFile>,

    /// Result of the search for the PDB that a PE program was linked with.
    pub pdb: Option<DebugFile>,
}

/// Result of the search for the separate debug file of a program.
///
/// A PE program uses a PDB (see [`pdb::locate`]), and an ELF program uses a split DWARF file (see
/// [`separate::locate`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DebugFile {
    /// The debug file was found at this path.
    Found(std::path::PathBuf),

    /// The program refers to a debug file that was not found in the searched locations.
    Missing {
        /// File name of the debug file in the program.
        name: String,
    },
}

/// Returns the debug information that is available for `program`, read from `source`.
///
/// Reads files, so call it on a worker. Returns an empty result for a raw image, or when `source`
/// or its archive member cannot be read.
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
    let dwarf = separate::carries_dwarf(&bytes);

    // Archive members are not searched for a separate debug file.
    let dwarf_file = member
        .is_none()
        .then(|| separate::locate(&bytes, source))
        .flatten()
        .map(|located| match located {
            separate::Located::Found(found) => DebugFile::Found(found.path),
            separate::Located::Missing(name) => DebugFile::Missing { name },
        });

    // Archive members are not searched for a PDB, the same as in `read`.
    let pdb =
        member
            .is_none()
            .then(|| pdb::record(&bytes))
            .flatten()
            .map(|record| match pdb::locate(&bytes, source) {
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

/// Registers `file`, chosen by the user, as the separate debug file for `source`.
///
/// # Errors
///
/// Returns a user-facing message if `source` cannot be opened or `file` does not match
/// (see [`separate::choose`]).
pub fn choose_debug_file(source: &Path, file: &Path) -> Result<(), String> {
    let cancel = kirin_analysis::Cancellation::default();
    let program = kirin_analysis::source::open(source, &cancel).map_err(|e| error_text(&e))?;
    separate::choose(&program.bytes, file)
}

/// Registers `pdb`, chosen by the user, as the PDB for `source`.
///
/// # Errors
///
/// Returns a user-facing message if `source` cannot be opened or `pdb` does not match
/// (see [`pdb::choose`]).
pub fn choose_pdb(source: &Path, pdb: &Path) -> Result<(), String> {
    let cancel = kirin_analysis::Cancellation::default();
    let file = kirin_analysis::source::open(source, &cancel).map_err(|e| error_text(&e))?;
    pdb::choose(&file.bytes, pdb)
}

/// Reads the debug info of the program in `source` as C declarations.
///
/// `member` selects an archive member. The sources are checked in this order. The first one with
/// debug info is read:
///
/// - DWARF in the file itself, with its dwz supplementary file.
/// - The separate DWARF debug file, for an ELF without DWARF.
/// - For a PE, the PDB that it was linked with, found beside it or in an open project.
///
/// Returns the declarations with the content identities of any external files that were read. Reads
/// files, so call it on a worker.
///
/// # Errors
///
/// Returns a message that says where Kirin looked when the program has no debug info. Returns an
/// error about the file if a file cannot be read.
pub fn declarations(
    source: &Path,
    member: Option<&str>,
) -> Result<(dwarf::Declarations, Vec<String>), String> {
    read(source, member, true, true).map_err(|unread| match unread {
        Unread::Absent(message) | Unread::Failed(message) => message,
    })
}

// Reason that `read` returns no declarations. Each variant contains a message for the user.
enum Unread {
    // The program has no debug info that Kirin can find. The message says where Kirin looked.
    Absent(String),
    // Debug info is present, but a file cannot be read.
    Failed(String),
}

impl From<dwarf::DwarfError> for Unread {
    fn from(error: dwarf::DwarfError) -> Self {
        match error {
            dwarf::DwarfError::Missing => Self::Absent(tr!("analysis-dwarf-missing")),
            dwarf::DwarfError::Source(error) => Self::Failed(error_text(&error)),
            dwarf::DwarfError::Unreadable(detail) => {
                Self::Failed(tr!("analysis-dwarf-unreadable", detail = detail))
            }
        }
    }
}

impl From<kirin_analysis::Error> for Unread {
    fn from(error: kirin_analysis::Error) -> Self {
        Self::Failed(error_text(&error))
    }
}

// Reads debug info as `declarations` does, but tries only the formats that are enabled.
fn read(
    source: &Path,
    member: Option<&str>,
    dwarf: bool,
    pdb: bool,
) -> Result<(dwarf::Declarations, Vec<String>), Unread> {
    let absent = if dwarf {
        let own = match member {
            Some(_) => dwarf::from_source(source, member)
                .map(|d| (d, Vec::new()))
                .map_err(Unread::from),
            None => own_dwarf(source),
        };

        match own {
            Ok(found) => return Ok(found),
            Err(Unread::Absent(message)) if member.is_none() => match separate_dwarf(source)? {
                Some(found) => return Ok(found),
                None => message,
            },
            Err(unread) => return Err(unread),
        }
    } else {
        tr!("debug-dwarf-off")
    };
    if !pdb || member.is_some() {
        return Err(Unread::Absent(absent));
    }
    let cancel = kirin_analysis::Cancellation::default();
    let object = kirin_analysis::source::open(source, &cancel)?;
    let Some(record) = pdb::record(&object.bytes) else {
        return Err(Unread::Absent(absent));
    };
    let Some((path, bytes)) = pdb::locate(&object.bytes, source) else {
        let name = record
            .path
            .rsplit(['\\', '/'])
            .next()
            .unwrap_or_default()
            .to_owned();
        return Err(Unread::Absent(tr!("debug-file-not-found", name = name)));
    };
    let declarations = pdb::declarations(&object.bytes, &bytes).map_err(Unread::Failed)?;
    let identity = kirin_analysis::source::identity(&path, &cancel)?;
    kirin_analysis::source::register(&identity, &path);
    Ok((declarations, vec![identity]))
}

// Reads the DWARF in `source` itself and its dwz supplementary file if it refers to one. The result
// lists an identity only for that supplementary file.
fn own_dwarf(source: &Path) -> Result<(dwarf::Declarations, Vec<String>), Unread> {
    let cancel = kirin_analysis::Cancellation::default();
    let object = kirin_analysis::source::open(source, &cancel)?;
    let sup = separate::supplementary(&object.bytes, source, &separate::roots())
        .map_err(|name| Unread::Failed(tr!("debug-supplementary-missing", name = name)))?;
    let declarations =
        dwarf::declarations_with(&object.bytes, sup.as_ref().map(|(_, bytes)| &bytes[..]))?;
    let mut files = Vec::new();

    if let Some((path, _)) = &sup {
        let identity = kirin_analysis::source::identity(path, &cancel)?;
        kirin_analysis::source::register(&identity, path);
        files.push(identity);
    }

    Ok((declarations, files))
}

// Reads the separate debug file of `source` with its supplementary file and returns their
// identities. Returns `None` if the program does not refer to a separate debug file. If the file is
// missing, returns `Unread::Absent`, the same as for a missing PDB.
fn separate_dwarf(source: &Path) -> Result<Option<(dwarf::Declarations, Vec<String>)>, Unread> {
    let cancel = kirin_analysis::Cancellation::default();
    let object = kirin_analysis::source::open(source, &cancel)?;

    let found = match separate::locate(&object.bytes, source) {
        None => return Ok(None),
        Some(separate::Located::Missing(name)) => {
            return Err(Unread::Absent(tr!("debug-file-not-found", name = name)));
        }
        Some(separate::Located::Found(found)) => found,
    };
    let declarations = dwarf::declarations_with(
        &found.bytes,
        found.sup.as_ref().map(|(_, bytes)| &bytes[..]),
    )?;
    let mut files = Vec::new();

    for path in std::iter::once(&found.path).chain(found.sup.as_ref().map(|(path, _)| path)) {
        let identity = kirin_analysis::source::identity(path, &cancel)?;
        kirin_analysis::source::register(&identity, path);
        files.push(identity);
    }

    Ok(Some((declarations, files)))
}

// Returns the display name of the first `DW_LANG_…` language that is neither C nor assembly.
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
