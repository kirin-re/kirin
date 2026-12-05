//! Reads function extents from the unwind table (`.eh_frame`) of a linked ELF file.
//!
//! The extents join engine functions that belong to the same source function.

use kirin_core::program::Program;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

/// Returns the address ranges that `.eh_frame` describes, sorted by start.
///
/// There is one range per function or per separately placed function fragment. The result
/// is empty for anything but a linked ELF file with such a table. Object files are skipped
/// because their addresses still need relocation.
pub(crate) fn extents(bytes: &[u8]) -> Vec<Range<u64>> {
    use gimli::UnwindSection;
    use object::{Object, ObjectSection};
    let Ok(file) = object::File::parse(bytes) else {
        return vec![];
    };
    if file.format() != object::BinaryFormat::Elf || file.kind() == object::ObjectKind::Relocatable
    {
        return vec![];
    }

    let Some(section) = file.section_by_name(".eh_frame") else {
        return vec![];
    };

    let Ok(data) = section.data() else {
        return vec![];
    };
    let endian = if file.is_little_endian() {
        gimli::RunTimeEndian::Little
    } else {
        gimli::RunTimeEndian::Big
    };
    let mut table = gimli::EhFrame::new(data, endian);
    table.set_address_size(if file.is_64() { 8 } else { 4 });
    let mut bases = gimli::BaseAddresses::default().set_eh_frame(section.address());

    if let Some(text) = file.section_by_name(".text") {
        bases = bases.set_text(text.address());
    }

    if let Some(got) = file.section_by_name(".got") {
        bases = bases.set_got(got.address());
    }
    let mut found = Vec::new();
    let mut entries = table.entries(&bases);

    while let Ok(Some(entry)) = entries.next() {
        let gimli::CieOrFde::Fde(partial) = entry else {
            continue;
        };
        let Ok(fde) = partial.parse(|table, bases, offset| table.cie_from_offset(bases, offset))
        else {
            continue;
        };
        let start = fde.initial_address();
        let end = start.saturating_add(fde.len());

        if end > start {
            found.push(start..end);
        }
    }
    found.sort_unstable_by_key(|range| (range.start, range.end));

    found
}

/// Joins unnamed engine functions inside an unwind extent to the function at its start.
///
/// GCC moves the rarely run paths of a function into a fragment of their own (`f.cold`),
/// with its own unwind entry, and the hot code jumps into it at several points. The engine
/// starts a function at each jump target.
///
/// - The function at the start of the extent is extended to the end of the extent.
/// - The joined starts stay flow roots (`Program::inner_entries`), since nothing in the
///   fragment reaches them.
/// - Named functions inside an extent are kept, and they bound the extended function.
pub(crate) fn join_fragments(program: &mut Program, extents: &[Range<u64>]) {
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

    for extent in extents {
        if !starts.contains_key(&extent.start) {
            continue;
        }
        let mut end = extent.end;

        for (&start, &unnamed) in starts.range(extent.start + 1..extent.end) {
            if unnamed {
                inner.insert(start);
            } else {
                end = start;
                break;
            }
        }
        let entry = ends.entry(extent.start).or_insert(end);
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

    // Only starts that an extended function still covers stay inner entries.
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
            // A named function inside an extent is kept and bounds it.
            function("sub_1020", 0x1020, 0x1028),
            function("alias", 0x1030, 0x1040),
            function("sub_1038", 0x1038, 0x1040),
            // No unwind entry starts here: left alone.
            function("sub_1050", 0x1050, 0x1058),
            function("sub_1058", 0x1058, 0x1060),
        ]
        .into();
        join_fragments(
            &mut program,
            &[0x1000..0x1020, 0x1020..0x1040, 0x1048..0x1060],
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
