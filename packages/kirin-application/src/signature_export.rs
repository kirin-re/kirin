//! Exporting a program's named functions as a signature file (File →
//! Export → FLIRT signatures… / Function ID database…), so other
//! programs built from the same code are named by it. The engine writes the
//! file (`kirin_kuna::signature_export`); this decides what goes in.
use crate::knowledge::Knowledge;
use kirin_domain::{analysis::SignatureKind, program::Program};
use std::{collections::BTreeSet, path::Path};

pub use kirin_kuna::signature_export::Exported;

/// The functions an export writes, by start: every function with a real
/// name (the user's, else analysis'), except placeholders (`sub_…`) and
/// the stubs and externals named after imports, which hold no code of the
/// library they name.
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
            let name = crate::symbols::name(program, knowledge, function.start)?;
            (!kirin_kuna::identify::is_placeholder(name)).then(|| (function.start, name.to_owned()))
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
        program.functions[count - 1].name = "puts".into();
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
}
