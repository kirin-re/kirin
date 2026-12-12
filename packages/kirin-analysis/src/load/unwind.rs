//! Functions joined by unwind extents.
//!
//! The engine can split one source function into several functions. Kirin joins them again with the
//! extents of the program's unwind data.
//!
//! The extents come from the unwind tables of the program (`.eh_frame` on ELF and `.pdata` on PE)
//! or from the Go function table. The engine reads them while loading (`functions --load-facts`).
//! Each extent is the address range of a single function or of a separately placed fragment.

use kirin_core::program::Program;
use std::collections::{BTreeMap, BTreeSet};

/// Joins unnamed engine functions inside an unwind extent to the function at its start.
///
/// GCC moves the rarely run paths of a function into a fragment of its own (`f.cold`). The
/// fragment has its own unwind entry. The hot code jumps into it at several points. The
/// engine starts a function at each jump target.
///
/// - The function at the start of the extent is extended to the end of the extent, or to the
///   next named function inside it.
/// - The joined starts are inner entries (`Program::inner_entries`), since jumps from other code
///   reach them.
/// - Named functions inside an extent are kept. The extended function ends before them.
pub(crate) fn join_fragments(program: &mut Program, extents: &[(u64, u64)]) {
    if extents.is_empty() {
        return;
    }
    program.functions.sort_by_key(|f| f.start);
    let starts: BTreeMap<u64, bool> = program
        .functions
        .iter()
        .map(|f| (f.start, placeholder(&f.name, f.start)))
        .collect();
    let mut inner = BTreeSet::new();
    let mut ends = BTreeMap::new();

    for &(extent_start, extent_end) in extents {
        if !starts.contains_key(&extent_start) {
            continue;
        }
        let mut end = extent_end;

        for (&start, &unnamed) in starts.range(extent_start + 1..extent_end) {
            if unnamed {
                inner.insert(start);
            } else {
                end = start;
                break;
            }
        }
        let entry = ends.entry(extent_start).or_insert(end);
        *entry = (*entry).max(end);
    }

    if inner.is_empty() {
        return;
    }
    program.functions.retain(|f| !inner.contains(&f.start));
    let starts: Vec<u64> = program.functions.iter().map(|f| f.start).collect();
    let bounds: Vec<Option<u64>> = starts
        .iter()
        .enumerate()
        .map(|(index, start)| {
            let end = *ends.get(start)?;
            let next = starts.get(index + 1).copied().unwrap_or(u64::MAX);
            Some(end.min(next).min(program.mapped_end(*start, true)?))
        })
        .collect();

    for (function, bound) in program.functions.iter_mut().zip(bounds) {
        if let Some(bound) = bound {
            function.end = function.end.max(bound);
        }
    }

    // Only starts that an extended function still covers are inner entries.
    program.inner_entries = inner
        .into_iter()
        .filter(|start| {
            program
                .functions
                .iter()
                .any(|f| f.start < *start && *start < f.end)
        })
        .collect();
}

// Returns `true` if `name` is the engine placeholder for the function at `start`.
fn placeholder(name: &str, start: u64) -> bool {
    name.strip_prefix("sub_")
        .and_then(|hex| u64::from_str_radix(hex, 16).ok())
        == Some(start)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kirin_core::program::Function;

    fn function(name: &str, start: u64, end: u64) -> Function {
        Function {
            name: name.into(),
            start,
            end,
            blocks: vec![],
            isa: None,
            noreturn: false,
            name_source: Default::default(),
        }
    }

    #[test]
    fn cold_fragments_join_their_unwind_entry() {
        let mut program = kirin_core::program::sample();
        program.functions = vec![
            // A cold fragment the engine split at every jump into it.
            function("sub_1000", 0x1000, 0x1008),
            function("sub_1008", 0x1008, 0x1010),
            function("sub_1010", 0x1010, 0x1020),
            // A named function inside an extent is kept. The extended function ends before it.
            function("sub_1020", 0x1020, 0x1028),
            function("alias", 0x1030, 0x1040),
            function("sub_1038", 0x1038, 0x1040),
            // No unwind entry starts here, so the function is left alone.
            function("sub_1050", 0x1050, 0x1058),
            function("sub_1058", 0x1058, 0x1060),
        ]
        .into();
        join_fragments(
            &mut program,
            &[(0x1000, 0x1020), (0x1020, 0x1040), (0x1048, 0x1060)],
        );
        let functions: Vec<_> = program
            .functions
            .iter()
            .map(|f| (f.name.as_str(), f.start, f.end))
            .collect();
        assert_eq!(
            functions,
            [
                ("sub_1000", 0x1000, 0x1020),
                ("sub_1020", 0x1020, 0x1030),
                ("alias", 0x1030, 0x1040),
                ("sub_1038", 0x1038, 0x1040),
                ("sub_1050", 0x1050, 0x1058),
                ("sub_1058", 0x1058, 0x1060),
            ]
        );
        assert_eq!(
            program.inner_entries.into_iter().collect::<Vec<_>>(),
            [0x1008, 0x1010]
        );
    }
}
