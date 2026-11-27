//! Compose explicit user intent over an immutable automatic-analysis snapshot.
//! Run on a worker: code ranges may invoke the engine. Never cache the result as
//! the automatic baseline, or undo would lose the facts it needs to restore.
use crate::knowledge::{Classification, Knowledge};
use kirin_domain::program::Program;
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
        if entry.classification == Classification::Undefined {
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
    if cancelled() {
        return Err("Classification cancelled".into());
    }
    program.listing().map_err(str::to_owned)?;
    Ok((program, notes))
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
}
