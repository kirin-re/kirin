//! Mapping between decompiled text and the addresses that it was decompiled from.
//!
//! The functions here cover the selection of a span of text, the function in which an address is
//! decompiled, and bytes that the user marked unclassified.

use kirin_core::{decompiler::DecompilerOutput, program::Program};

/// Returns `true` if `address` is in bytes that the user marked unclassified.
pub fn manually_unclassified(
    program: &Program,
    knowledge: &crate::knowledge::Knowledge,
    address: u64,
) -> bool {
    knowledge.classifications(program).is_ok_and(|ranges| {
        ranges.iter().any(|entry| {
            entry.classification == crate::knowledge::Classification::Undefined
                && entry.range.contains(&address)
        })
    })
}

/// Returns a warning about the bytes that the user marked unclassified inside `function`.
///
/// The decompiler decodes all bytes of a function, whatever the user marked, so the warning lists
/// those bytes instead of hiding them. The ranges of `body` count as part of the function.
pub(super) fn unclassified_warning(
    program: &Program,
    knowledge: &crate::knowledge::Knowledge,
    function: u64,
    body: &[std::ops::Range<u64>],
) -> Option<String> {
    let ranges = knowledge.classifications(program).ok()?;
    let extent = program
        .functions
        .binary_search_by_key(&function, |f| f.start)
        .ok()
        .map(|index| function..program.functions[index].end);
    let covered: Vec<std::ops::Range<u64>> =
        extent.into_iter().chain(body.iter().cloned()).collect();
    let mut found: Vec<std::ops::Range<u64>> = ranges
        .iter()
        .filter(|entry| entry.classification == crate::knowledge::Classification::Undefined)
        .filter_map(|entry| {
            covered
                .iter()
                .filter(|range| range.start < entry.range.end && entry.range.start < range.end)
                .map(|range| entry.range.start.max(range.start)..entry.range.end.min(range.end))
                .reduce(|a, b| a.start.min(b.start)..a.end.max(b.end))
        })
        .collect();
    found.sort_by_key(|range| range.start);
    let first = found.first()?;
    let bytes: u64 = found.iter().map(|range| range.end - range.start).sum();
    let range = format!("0x{:x}–0x{:x}", first.start, first.end);
    Some(match found.len() - 1 {
        0 => tr!("decompile-unclassified-bytes", bytes = bytes, range = range),
        more => tr!(
            "decompile-unclassified-ranges",
            bytes = bytes,
            range = range,
            more = more
        ),
    })
}

/// Returns the selection of the instructions that the text range `text` maps to.
///
/// Every mapped instruction is selected in full. This includes the bytes of the last one.
/// Sparse mappings give separate ranges, so unrelated code between them stays out of the selection.
/// For an empty `text`, the object at its first address is selected if that address is mapped.
///
/// # Returns
///
/// Returns `None` in these cases:
///
/// - `result` comes from another image, address space, or program revision.
/// - No address maps into `text`.
/// - A mapped address is outside a decoded instruction.
pub fn selection_for_text(
    result: &DecompilerOutput,
    program: &Program,
    text: std::ops::Range<usize>,
) -> Option<kirin_core::Selection> {
    use kirin_core::Selection;
    if result.function.image != program.image
        || result.function.address_space != program.address_space
        || result.revision != program.revision
    {
        return None;
    }
    let addresses = result.addresses_for_selection(text.clone());
    let first = *addresses.first()?;
    if text.is_empty() {
        return program
            .regions
            .iter()
            .any(|r| r.contains(first))
            .then(|| Selection::Object(program.location(first)));
    }
    let mut ranges = Vec::new();

    for address in addresses {
        let index = program
            .instructions
            .partition_point(|instruction| instruction.address <= address);
        let instruction = program.instructions.get(index.checked_sub(1)?)?;
        let end = instruction
            .address
            .checked_add(instruction.bytes.len() as u64)?;
        if address >= end || !program.contains_range(&(instruction.address..end)) {
            return None;
        }
        ranges.push(instruction.address..end);
    }
    Selection::from_ranges(program.location(first), ranges)
}

/// Returns the start of the function to decompile for `address`.
///
/// The function of `preferred` (the result already on screen) is returned when all of these
/// conditions hold:
///
/// - `preferred` is from the same image and address space, and it contains `address`.
/// - `preferred` is the output of a function that still exists in `program`.
/// - Either `from_preferred` is set, or `preferred` is from the current revision and `address` does
///   not start a function.
///
/// Otherwise the start of the function that contains `address` is returned, or `None` if no
/// function contains it.
pub fn function_for_address(
    program: &Program,
    address: u64,
    preferred: Option<&DecompilerOutput>,
    from_preferred: bool,
) -> Option<u64> {
    let ordinary = program.function_at(address).map(|function| function.start);
    if let Some(result) = preferred
        && result.function.image == program.image
        && result.function.address_space == program.address_space
        && result.contains_address(address)
        && program
            .functions
            .iter()
            .any(|function| function.start == result.function.virtual_address)
        && (from_preferred || (result.revision == program.revision && ordinary != Some(address)))
    {
        return Some(result.function.virtual_address);
    }
    ordinary
}

#[cfg(test)]
mod tests {
    use super::selection_for_text;
    use kirin_core::{
        Selection,
        decompiler::{DecompilerOutput, LineMapping},
        program::sample,
    };
    #[test]
    fn detached_keyd_body_keeps_its_owner_without_capturing_intervening_functions() {
        let captured: serde_json::Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/identifiers/keyd-keyboard.json"
        ))
        .unwrap();
        let function = &captured["functions"][0];
        let mut program = sample();
        let template = program.functions[0].clone();

        program.functions = [
            (0x400fd7, 0x40103b, "create_virtual_keyboard.cold"),
            (0x405000, 0x405020, "other"),
            (0x410e50, 0x411000, "create_virtual_keyboard"),
        ]
        .into_iter()
        .map(|(start, end, name)| {
            let mut f = template.clone();
            f.start = start;
            f.end = end;
            f.name = name.into();
            f
        })
        .collect();

        let mut output = DecompilerOutput {
            tokens: Vec::new(),
            rejected: Vec::new(),
            types: Vec::new(),
            function: program.location(0x410e50),
            revision: program.revision,
            name: "create_virtual_keyboard".into(),
            language: "c".into(),
            code: function["code"].as_str().unwrap().into(),
            body: function["ranges"]
                .as_array()
                .unwrap()
                .iter()
                .map(|range| range["start"].as_u64().unwrap()..range["end"].as_u64().unwrap())
                .collect(),
            mappings: function["line_mappings"]
                .as_array()
                .unwrap()
                .iter()
                .map(|mapping| LineMapping {
                    line: mapping["line_number"].as_u64().unwrap() as usize,
                    addresses: serde_json::from_value(mapping["addresses"].clone()).unwrap(),
                })
                .collect(),
            variables: vec![],
            comments: vec![],
            warnings: vec![],
            identifiers: Default::default(),
        };
        let line = output.line_range(11).unwrap();

        assert_eq!(
            output.addresses_for_selection(line.start..line.start),
            vec![0x401018]
        );
        assert_eq!(program.function_at(0x401018).unwrap().start, 0x400fd7);

        for own in [false, true] {
            assert_eq!(
                super::function_for_address(&program, 0x401018, Some(&output), own),
                Some(0x410e50)
            );
            assert_eq!(
                super::function_for_address(&program, 0x405001, Some(&output), own),
                Some(0x405000)
            );
        }

        assert_eq!(
            super::function_for_address(&program, 0x400fd7, Some(&output), false),
            Some(0x400fd7)
        );
        assert_eq!(
            super::function_for_address(&program, 0x400fd7, Some(&output), true),
            Some(0x410e50)
        );

        // Background decoding changes the revision, but the user still means the same function.
        program.revision += 1;
        assert_eq!(
            super::function_for_address(&program, 0x401018, Some(&output), true),
            Some(0x410e50)
        );

        output.function.image = "another-image".into();
        assert_eq!(
            super::function_for_address(&program, 0x401018, Some(&output), true),
            Some(0x400fd7)
        );
    }

    #[test]
    fn unclassified_bytes_inside_a_function_are_reported() {
        use crate::decompile::{manually_unclassified, unclassified_warning};
        use crate::knowledge::{Classification, Knowledge};
        let program = sample();
        let path = std::env::temp_dir().join(format!(
            "kirin-unclassified-{}.kirin",
            crate::scratch::unique()
        ));
        let knowledge = Knowledge::load_at(&program, None, path.clone()).unwrap();
        let function = program.functions[0].clone();

        assert_eq!(
            unclassified_warning(&program, &knowledge, function.start, &[]),
            None
        );

        let inside = function.start + 1..function.start + 3;
        let knowledge = knowledge
            .classify(
                knowledge.revision(),
                &program,
                inside.clone(),
                Some(Classification::Undefined),
            )
            .unwrap();
        assert!(manually_unclassified(&program, &knowledge, inside.start));
        assert!(!manually_unclassified(&program, &knowledge, function.start));
        let warning = unclassified_warning(&program, &knowledge, function.start, &[]).unwrap();
        assert!(
            warning.contains(&format!(
                "2 unclassified bytes at 0x{:x}–0x{:x}",
                inside.start, inside.end
            )),
            "{warning}"
        );

        // A range outside the function and its body is not reported.
        let other = program.functions[1].start;
        assert_eq!(unclassified_warning(&program, &knowledge, other, &[]), None);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn mapped_text_spans_include_complete_instructions_and_reject_stale_sources() {
        let program = sample();
        let mut code = DecompilerOutput {
            tokens: Vec::new(),
            rejected: Vec::new(),
            types: Vec::new(),
            body: Vec::new(),
            identifiers: Default::default(),
            function: program.location(0x1000),
            revision: program.revision,
            name: "main".into(),
            language: "c".into(),
            code: "first();\n// no mapping\nsecond();\n".into(),
            warnings: vec![],
            comments: vec![],
            variables: vec![],
            mappings: vec![
                LineMapping {
                    line: 1,
                    addresses: vec![0x1001],
                },
                LineMapping {
                    line: 3,
                    addresses: vec![0x1009, 0x100a],
                },
            ],
        };

        assert_eq!(
            selection_for_text(&code, &program, 0..code.code.len()),
            Some(Selection::Ranges {
                start: program.location(0x1001),
                ranges: vec![0x1001..0x1004, 0x1009..0x100e]
            })
        );
        assert_eq!(
            selection_for_text(&code, &program, 0..0),
            Some(Selection::Object(program.location(0x1001)))
        );
        assert!(selection_for_text(&code, &program, 9..12).is_none());
        code.revision += 1;
        assert!(selection_for_text(&code, &program, 0..8).is_none());
        code.revision = program.revision;
        code.function.image = "other".into();
        assert!(selection_for_text(&code, &program, 0..8).is_none());
    }
}
