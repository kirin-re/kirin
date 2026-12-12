//! Exports named functions as FLIRT or Function ID signature files.
//!
//! Other programs built from the same code can then be named from the file. This module
//! chooses which functions go in. The engine writes the file
//! (`kirin_analysis::signatures::export`).

use crate::knowledge::Knowledge;
use kirin_core::{
    analysis::SignatureKind,
    program::{NameSource, Program},
};
use std::{collections::BTreeSet, path::Path};

/// Summary of a signature file that an export wrote.
pub use kirin_analysis::signatures::export::Exported;

/// Returns the start and name of every function that an export writes.
///
/// A function is exported if its name is real rather than made up by analysis:
///
/// - A name the user gave, in any spelling.
/// - A name from the program ([`NameSource`]), such as a symbol, debug information,
///   or a signature match.
///
/// Import stubs and externals are left out, because they contain no code of the library
/// being exported.
pub fn exportable(program: &Program, knowledge: Option<&Knowledge>) -> Vec<(u64, String)> {
    let imports: BTreeSet<u64> = crate::linkage::resolve(program)
        .imports
        .into_iter()
        .filter(|reached| reached.function)
        .map(|reached| reached.address)
        .collect();
    program
        .functions
        .iter()
        .filter(|function| !imports.contains(&function.start))
        .filter_map(|function| {
            if let Some(name) = crate::symbols::user_name(program, knowledge, function.start) {
                return Some((function.start, name.to_owned()));
            }
            (function.name_source != NameSource::Generated)
                .then(|| (function.start, function.name.clone()))
        })
        .collect()
}

/// Writes `functions` of `program`, as returned by [`exportable`], to a signature file at `path`.
///
/// The file stem of `path` becomes the library name in the signature file.
///
/// # Errors
///
/// Returns an error if the engine fails to write the file.
pub fn export(
    program: &Program,
    functions: &[(u64, String)],
    source: &Path,
    kind: SignatureKind,
    path: &Path,
) -> Result<Exported, String> {
    let library = path
        .file_stem()
        .map_or_else(String::new, |stem| stem.to_string_lossy().into_owned());
    let types = crate::decompile::engine_types(program, &program.debug.types);
    kirin_analysis::Engine::discover()
        .export_signatures(
            source,
            program,
            functions,
            kind,
            path,
            &library,
            &types,
            &Default::default(),
        )
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholders_and_import_stubs_are_not_exported() {
        let mut program = kirin_core::program::sample();
        let last = program.functions.iter().map(|f| f.end).max().unwrap();

        for start in [last + 0x10, last + 0x20] {
            let mut function = program.functions[0].clone();
            (function.start, function.end) = (start, start + 8);
            program.functions.push(function);
        }

        let starts: Vec<u64> = program.functions.iter().map(|f| f.start).collect();
        let count = starts.len();

        for function in program.functions.iter_mut() {
            function.name = format!("sub_{:x}", function.start);
        }

        program.functions[0].name = "parse_header".into();
        program.functions[0].name_source = NameSource::Symbol;
        program.functions[count - 1].name = "puts".into();
        program.functions[count - 1].name_source = NameSource::Symbol;
        program.linkage.imports.push(kirin_core::linkage::Import {
            name: "puts".into(),
            library: None,
            kind: Default::default(),
            slot: None,
            stub: None,
            demangled: None,
            address: None,
        });

        let names: Vec<_> = exportable(&program, None)
            .into_iter()
            .filter(|(start, _)| starts.contains(start))
            .collect();
        assert_eq!(names, [(starts[0], "parse_header".to_owned())]);
    }

    fn fresh(program: &Program) -> (Knowledge, std::path::PathBuf) {
        let path = std::env::temp_dir().join(format!(
            "kirin-signature-export-{}.kirin",
            crate::scratch::unique()
        ));
        (
            Knowledge::load_at(program, None, path.clone()).unwrap(),
            path,
        )
    }

    #[test]
    fn a_symbol_spelled_as_a_placeholder_is_exported() {
        let mut program = kirin_core::program::sample();
        let start = program.functions[0].start;
        let name = format!("sub_{start:x}");
        program.functions[0].name = name.clone();
        assert!(!exportable(&program, None).iter().any(|(s, _)| *s == start));
        let mut labels = std::collections::BTreeMap::new();
        labels.insert(start, name.clone());
        program.functions[0].name_source =
            kirin_analysis::signatures::engine_name_source(&labels, start, &name);
        assert!(exportable(&program, None).contains(&(start, name)));
    }

    #[test]
    fn a_generated_function_is_exported_once_the_user_names_it() {
        let mut program = kirin_core::program::sample();
        let start = program.functions[0].start;
        let name = format!("sub_{start:x}");
        program.functions[0].name = name.clone();
        program.functions[0].name_source = NameSource::Generated;
        let (knowledge, path) = fresh(&program);
        assert!(
            !exportable(&program, Some(&knowledge))
                .iter()
                .any(|(s, _)| *s == start)
        );

        // The user name is spelled exactly like the placeholder it replaces.
        let named = knowledge
            .edit(
                0,
                &program,
                program.location(start),
                crate::knowledge::Property::Name,
                name.clone(),
            )
            .unwrap();
        assert!(exportable(&program, Some(&named)).contains(&(start, name.clone())));
        let _ = std::fs::remove_file(&path);
        let (knowledge, path) = fresh(&program);

        // Without a name, a signature alone is not exported, because each entry in a signature
        // file is a name.
        let signature = kirin_core::types::Signature {
            ret: kirin_core::types::TypeExpr::Bool,
            params: vec![],
            variadic: false,
        };
        let prototype = crate::knowledge::Prototype {
            signature: Some(Some(signature)),
            ..Default::default()
        };
        let typed = knowledge
            .edit_function(0, &program, start, None, prototype, &[])
            .unwrap();
        let exported = exportable(&program, Some(&typed));
        let _ = std::fs::remove_file(&path);
        assert!(!exported.iter().any(|(s, _)| *s == start));
    }
}
