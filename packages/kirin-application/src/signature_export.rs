//! Exporting a program's named functions as a signature file (File →
//! Export → FLIRT signatures… / Function ID database…), so other
//! programs built from the same code are named by it. The engine writes the
//! file (`kirin_kuna::signature_export`); this decides what goes in.
use crate::knowledge::Knowledge;
use kirin_domain::{
    analysis::SignatureKind,
    program::{NameSource, Program},
};
use std::{collections::BTreeSet, path::Path};

pub use kirin_kuna::signature_export::Exported;

/// The functions an export writes, by start, with their names: every
/// function whose name is its own, given by the user (any spelling) or by
/// the program ([`NameSource`]: a symbol, debug information or a signature
/// match), not one analysis made up. Import stubs and externals are left
/// out: they hold no code of the library they name.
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

/// Writes `functions` of `program` (from [`exportable`]) to `path`. A
/// FLIRT file names its library after the file.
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
    kirin_kuna::Kuna::discover()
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
        let mut program = kirin_domain::program::sample();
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
        program.linkage.imports.push(kirin_domain::linkage::Import {
            name: "puts".into(),
            library: None,
            kind: Default::default(),
            slot: None,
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
            "kirin-signature-export-{}-{}.kirin",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        (
            Knowledge::load_at(program, None, path.clone()).unwrap(),
            path,
        )
    }

    #[test]
    fn a_symbol_spelled_as_a_placeholder_is_exported() {
        let mut program = kirin_domain::program::sample();
        let start = program.functions[0].start;
        let name = format!("sub_{start:x}");
        program.functions[0].name = name.clone();
        assert!(!exportable(&program, None).iter().any(|(s, _)| *s == start));
        let mut labels = std::collections::BTreeMap::new();
        labels.insert(start, name.clone());
        program.functions[0].name_source =
            kirin_kuna::identify::engine_name_source(&labels, start, &name);
        assert!(exportable(&program, None).contains(&(start, name)));
    }

    #[test]
    fn a_generated_function_is_exported_once_the_user_names_it() {
        let mut program = kirin_domain::program::sample();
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
        // Its name, spelled as the placeholder it replaces.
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
        // A signature alone names nothing: the files hold names only.
        let signature = kirin_domain::types::Signature {
            ret: kirin_domain::types::TypeExpr::Bool,
            params: vec![],
            variadic: false,
        };
        let typed = knowledge
            .edit_signature(0, &program, start, Some(&signature))
            .unwrap();
        let exported = exportable(&program, Some(&typed));
        let _ = std::fs::remove_file(&path);
        assert!(!exported.iter().any(|(s, _)| *s == start));
    }
}
