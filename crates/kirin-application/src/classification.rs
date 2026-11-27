//! Compose explicit user intent over an immutable automatic-analysis snapshot.
//! Run on a worker: code ranges may invoke the engine. Never cache the result as
//! the automatic baseline, or undo would lose the facts it needs to restore.
use crate::knowledge::{Classification, Knowledge};
use kirin_domain::{
    data::DataType,
    program::{DefinedData, Program},
};
use std::{ops::Range, path::Path};

pub fn validate_decode(source: &Path, program: &Program, range: Range<u64>) -> Result<(), String> {
    kirin_kuna::Kuna::discover()
        .decode_range(source, program, range, &kirin_kuna::Cancellation::default())
        .map(|_| ())
        .map_err(|e| e.to_string())
}
pub fn validate_undefine(program: &Program, range: Range<u64>) -> Result<(), String> {
    validate_clear(program, &range)
}

#[derive(Clone, Default)]
pub struct ClassificationRequest {
    cancellation: kirin_kuna::Cancellation,
}
impl ClassificationRequest {
    pub fn cancel(&self) {
        self.cancellation.cancel();
    }
    pub fn run(
        &self,
        source: Option<&Path>,
        baseline: &Program,
        knowledge: &Knowledge,
    ) -> Result<(Program, Vec<String>), String> {
        let layout = knowledge.memory_layout(baseline)?;
        let mapped = layout
            .as_ref()
            .map(|layout| layout.apply(baseline, source))
            .transpose()?;
        compose(
            baseline,
            mapped.as_ref(),
            knowledge,
            |program, range| {
                let source = source.ok_or("Disassembly requires the original binary")?;
                kirin_kuna::Kuna::discover()
                    .decode_range(source, program, range, &self.cancellation)
                    .map_err(|error| error.to_string())
            },
            || self.cancellation.is_cancelled(),
        )
    }
}

fn compose(
    baseline: &Program,
    mapped: Option<&Program>,
    knowledge: &Knowledge,
    mut decode: impl FnMut(&Program, Range<u64>) -> Result<(Program, Vec<String>), String>,
    cancelled: impl Fn() -> bool,
) -> Result<(Program, Vec<String>), String> {
    let ranges = knowledge.classifications(baseline)?;
    let mut program = mapped.unwrap_or(baseline).clone();
    let mut notes = Vec::new();
    // Clear all overridden objects before decoding so the result does not depend
    // on whether an adjacent undefined range happens to sort before a code range.
    for entry in &ranges {
        if cancelled() {
            return Err("Classification cancelled".into());
        }
        clear(&mut program, &entry.range)?;
        // A function cannot begin on bytes the user declared to be something else.
        if entry.classification != Classification::Code {
            program
                .functions
                .retain(|f| !entry.range.contains(&f.start));
        }
    }
    for entry in &ranges {
        if cancelled() {
            return Err("Classification cancelled".into());
        }
        if entry.classification == Classification::Code {
            if !program.contains_range(&entry.range)
                || program
                    .analysis_exclusions
                    .iter()
                    .any(|r| r.start < entry.range.end && entry.range.start < r.end)
            {
                notes.push(format!(
                    "Saved disassembly at 0x{:x} is suspended by the memory layout override",
                    entry.range.start
                ));
                continue;
            }
            let (decoded, diagnostics) = decode(&program, entry.range.clone())?;
            program = decoded;
            notes.extend(diagnostics);
        }
    }
    let mut defined = false;
    for entry in &ranges {
        if cancelled() {
            return Err("Classification cancelled".into());
        }
        if let Classification::Data(kind) = entry.classification {
            let Some(bytes) = program.read(entry.range.clone()) else {
                notes.push(format!(
                    "Saved data at 0x{:x} is suspended because its bytes are not mapped",
                    entry.range.start
                ));
                continue;
            };
            define(&mut program, entry.range.start, &bytes, kind);
            defined = true;
        }
    }
    if defined {
        program.data.sort_by_key(|data| data.address);
    }
    if cancelled() {
        return Err("Classification cancelled".into());
    }
    program.listing().map_err(str::to_owned)?;
    Ok((program, notes))
}

/// Tile `bytes` with items of one type. A trailing partial item stays undefined.
fn define(program: &mut Program, start: u64, bytes: &[u8], kind: DataType) {
    let layout = program.layout;
    let unit = kind
        .unit(layout)
        .and_then(|unit| usize::try_from(unit).ok())
        .unwrap_or(bytes.len());
    if unit == 0 {
        return;
    }
    for (index, bytes) in bytes.chunks_exact(unit).enumerate() {
        let address = start + (index * unit) as u64;
        // Code decoded for an adjacent saved range may run into these bytes;
        // that instruction keeps them rather than producing an overlap.
        let end = address + unit as u64;
        let next = program.instructions.partition_point(|i| i.address < end);
        if program.instructions[..next]
            .iter()
            .rev()
            .take_while(|i| i.address + i.bytes.len() as u64 > address)
            .next()
            .is_some()
        {
            continue;
        }
        program.data.push(DefinedData {
            address,
            bytes: bytes.to_vec(),
            label: kind.label(address),
            display: kind.display(bytes, layout),
            kind,
        });
    }
}

/// Range a new item of this type would occupy at `address`. Strings extend
/// through their terminator; without one nearby the caller must select a range.
pub fn item_range(program: &Program, address: u64, kind: DataType) -> Result<Range<u64>, String> {
    let end = match kind {
        DataType::String(encoding) => {
            let limit = program
                .mapped_end(address, false)
                .ok_or("Address is not mapped")?
                .min(address.saturating_add(kirin_domain::data::STRING_SCAN_BYTES));
            let bytes = program
                .read(address..limit)
                .ok_or("Bytes are unavailable at this address")?;
            match encoding.terminated_len(&bytes) {
                Some(length) if length > encoding.unit() => address + length,
                Some(_) => return Err("There is no text at this address".into()),
                None => {
                    return Err(
                        "No string terminator found nearby. Select the string’s bytes first."
                            .into(),
                    );
                }
            }
        }
        _ => address
            .checked_add(kind.unit(program.layout).ok_or("Type is too large")?)
            .ok_or("Address overflow")?,
    };
    Ok(address..end)
}

fn validate_clear(program: &Program, range: &Range<u64>) -> Result<(), String> {
    let overlaps = |start: u64, length: usize| {
        start < range.end && start.saturating_add(length as u64) > range.start
    };
    // Old caches may retain bytes only inside their decoded objects. Refuse to
    // discard those objects until the binary has been reopened with byte backing.
    for (start, length) in program
        .instructions
        .iter()
        .map(|i| (i.address, i.bytes.len()))
        .chain(program.data.iter().map(|d| (d.address, d.bytes.len())))
        .filter(|(start, length)| overlaps(*start, *length))
    {
        let end = start
            .checked_add(length as u64)
            .ok_or("Object address overflow")?;
        let first = program
            .memory
            .partition_point(|block| block.start <= start)
            .checked_sub(1);
        let backed = first.is_some_and(|index| {
            let mut cursor = start;
            for block in &program.memory[index..] {
                if block.start > cursor {
                    return false;
                }
                cursor = cursor.max(block.start.saturating_add(block.length));
                if cursor >= end {
                    return true;
                }
            }
            false
        });
        if !backed {
            return Err(
                "Reopen the binary to retain its bytes before changing classification".into(),
            );
        }
    }
    Ok(())
}

fn clear(program: &mut Program, range: &Range<u64>) -> Result<(), String> {
    validate_clear(program, range)?;
    let overlaps = |start: u64, length: usize| {
        start < range.end && start.saturating_add(length as u64) > range.start
    };
    program
        .instructions
        .retain(|i| !overlaps(i.address, i.bytes.len()));
    program.data.retain(|d| !overlaps(d.address, d.bytes.len()));
    for function in &mut program.functions {
        if function.start < range.end && function.end > range.start {
            function.blocks.clear();
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kirin_domain::program::MemoryBlock;
    struct Database(std::path::PathBuf);
    impl Drop for Database {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }
    fn fixture() -> (Program, Knowledge, Database) {
        let mut program = kirin_domain::program::sample();
        program.memory = program
            .instructions
            .iter()
            .map(|i| (i.address, i.bytes.clone()))
            .chain(program.data.iter().map(|d| (d.address, d.bytes.clone())))
            .map(|(start, bytes)| MemoryBlock {
                start,
                length: bytes.len() as u64,
                file_offset: 0,
                bytes: bytes.into(),
            })
            .collect();
        program.memory.sort_by_key(|block| block.start);
        let database = Database(std::env::temp_dir().join(format!(
                "kirin-compose-{}-{}.kirin",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            )));
        let knowledge = Knowledge::load_at(&program, None, database.0.clone()).unwrap();
        (program, knowledge, database)
    }
    fn without_engine(program: &Program, knowledge: &Knowledge) -> Program {
        compose(
            program,
            None,
            knowledge,
            |_, _| panic!("undefined must not invoke decoder"),
            || false,
        )
        .unwrap()
        .0
    }
    #[test]
    fn undefine_preserves_bytes_and_undo_restores_original_analysis() {
        let (baseline, knowledge, _database) = fixture();
        let before = serde_json::to_value(&baseline).unwrap();
        let undefined = knowledge
            .classify(
                0,
                &baseline,
                0x1000..0x1004,
                Some(Classification::Undefined),
            )
            .unwrap();
        let composed = without_engine(&baseline, &undefined);
        assert!(composed.instructions.iter().all(|i| i.address >= 0x1004));
        assert!(composed.function_at(0x1000).is_none());
        for address in 0x1000..0x1004 {
            assert_eq!(composed.byte_at(address), baseline.byte_at(address));
        }
        assert_eq!(serde_json::to_value(&baseline).unwrap(), before);
        let restored = without_engine(&baseline, &undefined.undo(1).unwrap());
        assert_eq!(serde_json::to_value(restored).unwrap(), before);
        let data = knowledge.classify(
            2,
            &baseline,
            0x2000..0x2001,
            Some(Classification::Undefined),
        );
        assert!(data.is_err(), "stale knowledge cannot edit after undo");
    }
    #[test]
    fn disjoint_classifications_recompose_through_undo_redo_and_annotation_history() {
        use crate::knowledge::Property;
        let (baseline, initial, database) = fixture();
        let selected = [0x1000..0x1001, 0x1004..0x1006];
        let undefined = initial
            .classify_ranges(0, &baseline, &selected, Some(Classification::Undefined))
            .unwrap();
        let removed = without_engine(&baseline, &undefined);
        assert!(
            removed
                .instructions
                .iter()
                .all(|i| !selected.iter().any(|r| r.contains(&i.address)))
        );
        assert!(removed.instructions.iter().any(|i| i.address == 0x1001));
        let named = undefined
            .edit(
                1,
                &baseline,
                baseline.location(0x1009),
                Property::Name,
                "dispatch".into(),
            )
            .unwrap();
        let undo_name = named.undo(2).unwrap();
        assert_eq!(
            undo_name.value(&baseline.location(0x1009), Property::Name),
            None
        );
        assert_eq!(
            serde_json::to_value(without_engine(&baseline, &undo_name)).unwrap(),
            serde_json::to_value(&removed).unwrap()
        );
        let undo_ranges = undo_name.undo(3).unwrap();
        assert_eq!(
            serde_json::to_value(without_engine(&baseline, &undo_ranges)).unwrap(),
            serde_json::to_value(&baseline).unwrap()
        );
        let redo_ranges = undo_ranges.redo(4).unwrap();
        assert_eq!(
            serde_json::to_value(without_engine(&baseline, &redo_ranges)).unwrap(),
            serde_json::to_value(&removed).unwrap()
        );
        let redo_name = redo_ranges.redo(5).unwrap();
        assert_eq!(
            redo_name.value(&baseline.location(0x1009), Property::Name),
            Some("dispatch")
        );

        let disassembled = redo_name
            .classify(
                6,
                &baseline,
                selected[0].clone(),
                Some(Classification::Code),
            )
            .unwrap();
        let compose_code = |knowledge: &Knowledge| {
            let mut decoded = Vec::new();
            let result = compose(
                &baseline,
                None,
                knowledge,
                |program, range| {
                    decoded.push(range.clone());
                    let mut result = program.clone();
                    result.instructions.extend(
                        baseline
                            .instructions
                            .iter()
                            .filter(|i| range.contains(&i.address))
                            .cloned(),
                    );
                    result.instructions.sort_by_key(|i| i.address);
                    Ok((result, Vec::new()))
                },
                || false,
            )
            .unwrap()
            .0;
            assert_eq!(decoded, vec![selected[0].clone()]);
            result
        };
        let decoded = compose_code(&disassembled);
        assert!(decoded.instructions.iter().any(|i| i.address == 0x1000));
        assert!(decoded.instructions.iter().all(|i| i.address != 0x1004));
        let undo_code = disassembled.undo(7).unwrap();
        assert_eq!(
            serde_json::to_value(without_engine(&baseline, &undo_code)).unwrap(),
            serde_json::to_value(&removed).unwrap()
        );
        let reloaded = Knowledge::load_at(&baseline, None, database.0.clone()).unwrap();
        let redo_code = reloaded.redo(8).unwrap();
        assert_eq!(
            redo_code.value(&baseline.location(0x1009), Property::Name),
            Some("dispatch")
        );
        assert_eq!(
            serde_json::to_value(compose_code(&redo_code)).unwrap(),
            serde_json::to_value(decoded).unwrap()
        );
        for range in selected {
            for address in range {
                assert_eq!(removed.byte_at(address), baseline.byte_at(address));
            }
        }
    }
    #[test]
    fn code_replaces_data_and_adjacent_undefined_is_not_redecoded() {
        let (baseline, knowledge, _database) = fixture();
        let code = knowledge
            .classify(0, &baseline, 0x2000..0x2001, Some(Classification::Code))
            .unwrap();
        let undefined = code
            .classify(
                1,
                &baseline,
                0x2001..0x2004,
                Some(Classification::Undefined),
            )
            .unwrap();
        let mut calls = Vec::new();
        let (composed, notes) = compose(
            &baseline,
            None,
            &undefined,
            |program, range| {
                calls.push(range.clone());
                assert!(program.data.is_empty());
                let mut result = program.clone();
                let mut instruction = baseline.instructions[0].clone();
                instruction.address = range.start;
                instruction.bytes = vec![baseline.byte_at(range.start).unwrap()];
                result.instructions.push(instruction);
                result.instructions.sort_by_key(|i| i.address);
                Ok((result, vec!["decoder diagnostic".into()]))
            },
            || false,
        )
        .unwrap();
        assert_eq!(calls, vec![0x2000..0x2001]);
        assert_eq!(notes, ["decoder diagnostic"]);
        assert_eq!(composed.byte_at(0x2002), baseline.byte_at(0x2002));
        assert!(composed.listing().is_ok());
    }
    #[test]
    fn layout_removal_suspends_saved_code_and_undo_restores_intent() {
        let (baseline, knowledge, _database) = fixture();
        let code = knowledge
            .classify(0, &baseline, 0x1000..0x1001, Some(Classification::Code))
            .unwrap();
        let mut layout = crate::memory_layout::Layout::from_program(&baseline);
        layout.blocks.retain(|b| b.start >= 0x2000);
        let edited = code
            .edit_memory_layout(1, &baseline, None, Some(layout.clone()))
            .unwrap();
        let mapped = layout.apply(&baseline, None).unwrap();
        let (program, notes) = compose(
            &baseline,
            Some(&mapped),
            &edited,
            |_, _| panic!("unmapped saved code must never invoke native decoder"),
            || false,
        )
        .unwrap();
        assert!(program.instructions.is_empty());
        assert_eq!(notes.len(), 1);
        assert_eq!(edited.classifications(&program).unwrap().len(), 1);
        let restored = edited.undo(2).unwrap();
        assert!(restored.memory_layout(&baseline).unwrap().is_none());
        let mut decoded = false;
        compose(
            &baseline,
            None,
            &restored,
            |program, range| {
                assert_eq!(range, 0x1000..0x1001);
                decoded = true;
                Ok((program.clone(), Vec::new()))
            },
            || false,
        )
        .unwrap();
        assert!(decoded);
    }
    #[test]
    fn cancellation_and_unbacked_snapshots_leave_baseline_untouched() {
        let (mut baseline, knowledge, _database) = fixture();
        let undefined = knowledge
            .classify(
                0,
                &baseline,
                0x1000..0x1001,
                Some(Classification::Undefined),
            )
            .unwrap();
        assert!(
            compose(&baseline, None, &undefined, |_, _| unreachable!(), || true)
                .unwrap_err()
                .contains("cancelled")
        );
        baseline.memory.clear();
        let before = serde_json::to_value(&baseline).unwrap();
        assert!(
            ClassificationRequest::default()
                .run(None, &baseline, &undefined)
                .unwrap_err()
                .contains("Reopen")
        );
        assert_eq!(serde_json::to_value(&baseline).unwrap(), before);
    }

    /// `.rodata` fully backed: a string, a pointer to `0x1009`, four u32
    /// values and a UTF-16 string, followed by zero fill.
    fn typed() -> (Program, Knowledge, Database) {
        let (mut program, knowledge, database) = fixture();
        let mut rodata = b"Hello, Kirin!\0\0\0".to_vec();
        rodata.extend(0x1009u64.to_le_bytes());
        for value in [1u32, 2, 0xffff_fffe, 4] {
            rodata.extend(value.to_le_bytes());
        }
        rodata.extend([b'o', 0, b'k', 0, 0, 0]);
        program.memory.retain(|block| block.start < 0x2000);
        program.memory.push(MemoryBlock {
            start: 0x2000,
            length: 0x40,
            file_offset: 0,
            bytes: rodata.into(),
        });
        (program, knowledge, database)
    }
    #[test]
    fn typed_data_tiles_ranges_reads_backing_and_indexes_pointers() {
        use kirin_domain::data::{DataType, Encoding, Scalar};
        let (baseline, initial, _database) = typed();
        let u32 = DataType::Scalar(Scalar::Unsigned(4));
        let string = DataType::String(Encoding::Utf16);
        assert_eq!(item_range(&baseline, 0x2028, string), Ok(0x2028..0x202e));
        assert_eq!(
            item_range(&baseline, 0x2000, DataType::String(Encoding::Ascii)),
            Ok(0x2000..0x200e)
        );
        assert!(item_range(&baseline, 0x2030, string).is_err());
        let defined = [
            (0x2010..0x2018, DataType::Scalar(Scalar::Pointer)),
            (0x2018..0x2028, u32),
            (0x2028..0x202e, string),
        ]
        .into_iter()
        .enumerate()
        .fold(initial, |document, (revision, (range, kind))| {
            document
                .classify(
                    revision as u64,
                    &baseline,
                    range,
                    Some(Classification::Data(kind)),
                )
                .unwrap()
        });
        let program = without_engine(&baseline, &defined);
        let shown: Vec<_> = program
            .data
            .iter()
            .map(|d| (d.address, d.label.as_str(), d.display.as_str()))
            .collect();
        assert_eq!(
            shown,
            vec![
                (0x2000, "greeting", "\"Hello, Kirin!\""),
                (0x2010, "dat_2010", "ptr 0x1009"),
                (0x2018, "dat_2018", "u32 0x1"),
                (0x201c, "dat_201c", "u32 0x2"),
                (0x2020, "dat_2020", "u32 0xfffffffe"),
                (0x2024, "dat_2024", "u32 0x4"),
                (0x2028, "str_2028", "u\"ok\""),
            ]
        );
        let index = crate::references::Index::new(&program);
        let pointer = index.incoming(0x1009);
        assert!(
            pointer
                .iter()
                .any(|r| r.source == 0x2010
                    && r.kind == kirin_domain::program::ReferenceKind::Pointer)
        );
        assert_eq!(index.targets(&program, 0x2014)[0].target, 0x1009);
        assert!(index.targets(&program, 0x2018).is_empty());
        let rows = crate::reference_listing::rows(&program, &index, 0x2010, true, None);
        assert_eq!(rows[0].kind, "Pointer");
        assert_eq!(rows[0].instruction, "dat_2010: ptr");

        // Redefining inside a tiled range releases only the whole items it touches.
        let changed = defined
            .classify(
                3,
                &baseline,
                0x201d..0x201e,
                Some(Classification::Data(DataType::Scalar(Scalar::Unsigned(1)))),
            )
            .unwrap();
        let program = without_engine(&baseline, &changed);
        let around: Vec<_> = program
            .data
            .iter()
            .filter(|d| (0x2018..0x2028).contains(&d.address))
            .map(|d| (d.address, d.bytes.len()))
            .collect();
        assert_eq!(
            around,
            vec![(0x2018, 4), (0x201d, 1), (0x2020, 4), (0x2024, 4)]
        );
        assert_eq!(changed.undo_label(), Some("Define data"));
        let undone = without_engine(&baseline, &changed.undo(4).unwrap());
        assert_eq!(undone.data.len(), 7);
    }
    #[test]
    fn arrays_are_one_object_and_list_rows_of_elements() {
        use kirin_domain::{
            data::{DataType, Scalar},
            program::Row,
        };
        let (baseline, initial, _database) = typed();
        let array = DataType::Array {
            element: Scalar::Signed(4),
            count: 4,
        };
        assert!(
            initial
                .classify(
                    0,
                    &baseline,
                    0x2018..0x2024,
                    Some(Classification::Data(array))
                )
                .is_err()
        );
        assert!(
            initial
                .classify(
                    0,
                    &baseline,
                    0x2018..0x2019,
                    Some(Classification::Data(DataType::Scalar(Scalar::Unsigned(4))))
                )
                .is_err()
        );
        let document = initial
            .classify(
                0,
                &baseline,
                0x2018..0x2028,
                Some(Classification::Data(array)),
            )
            .unwrap();
        let program = without_engine(&baseline, &document);
        assert_eq!(program.data.iter().filter(|d| d.kind == array).count(), 1);
        let listing = program.listing().unwrap();
        let row = listing.row_for_address(0x2020).unwrap();
        assert_eq!(listing.row_for_address(0x2018), Some(row));
        match listing.row(row).unwrap() {
            Row::Data {
                address,
                length,
                display,
                ..
            } => {
                assert_eq!((address, length), (0x2018, 16));
                assert_eq!(display, "i32 1, 2, -2, 4");
            }
            other => panic!("{other:?}"),
        }
        let reopened = Knowledge::load_at(&baseline, None, _database.0.clone()).unwrap();
        assert_eq!(
            reopened.classifications(&baseline).unwrap()[0].classification,
            Classification::Data(array)
        );
    }
    #[test]
    fn pointer_arrays_list_one_element_per_row_with_targets() {
        use kirin_domain::{
            data::{DataType, Scalar},
            program::Row,
        };
        let (baseline, initial, _database) = typed();
        let document = initial
            .classify(
                0,
                &baseline,
                0x2010..0x2020,
                Some(Classification::Data(DataType::Array {
                    element: Scalar::Pointer,
                    count: 2,
                })),
            )
            .unwrap();
        let program = without_engine(&baseline, &document);
        let listing = program.listing().unwrap();
        let first = listing.row_for_address(0x2010).unwrap();
        assert_eq!(listing.row_for_address(0x2018), Some(first + 1));
        let Some(Row::Data { label, target, .. }) = listing.row(first + 1) else {
            panic!()
        };
        assert_eq!(label, "[1]");
        // 0x2_0000_0001 is not mapped, so it is a value rather than a reference.
        assert_eq!(target, Some(0x2_0000_0001));
        let index = crate::references::Index::new(&program);
        assert!(index.targets(&program, 0x2018).is_empty());
        assert_eq!(index.targets(&program, 0x2010)[0].target, 0x1009);
        let text =
            crate::linear::selection_parts(&program, &listing.row(first).unwrap(), None, false);
        assert!(
            text[1].as_ref().unwrap().contains("; → main+0x9"),
            "{text:?}"
        );
    }
}
