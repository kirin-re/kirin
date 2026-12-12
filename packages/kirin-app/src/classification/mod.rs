//! User knowledge over automatic analysis.
//!
//! Kirin applies user knowledge on top of an automatic-analysis snapshot.
//!
//! Composition runs on a worker thread because decoding classified code calls the engine, which is
//! a separate process. The composed program is a new value. The baseline is left unchanged.
//! Undoing an edit therefore restores the analysis as it was found.

mod publication;

pub use publication::Prepared;

use crate::knowledge::{Classification, Knowledge};
use kirin_core::{
    data::DataType,
    program::{DefinedData, Program},
};
use std::{ops::Range, path::Path};

/// Checks that the engine can decode `range` in `program`.
///
/// The decoding runs on a copy of `program`. The forms call this before they save a range as code,
/// so that an undecodable range is refused.
///
/// # Errors
///
/// Returns the engine's message when decoding fails.
pub fn validate_decode(source: &Path, program: &Program, range: Range<u64>) -> Result<(), String> {
    kirin_analysis::Engine::discover()
        .decode_ranges(
            source,
            &mut program.clone(),
            &[range],
            &kirin_analysis::Cancellation::default(),
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Returns the integer type that the Define integer command gives the item at `address` next.
///
/// The cycle runs through u8, u16, u32, and u64 and wraps around. When the item at `address` is not
/// one of these integers, or there is no item there, the cycle starts at u8 going forward and at
/// u64 going back.
pub fn cycled_integer(program: &Program, address: u64, forward: bool) -> DataType {
    use kirin_core::data::Scalar;
    const SIZES: [u8; 4] = [1, 2, 4, 8];
    let current = program
        .data
        .binary_search_by_key(&address, |d| d.address)
        .ok()
        .and_then(|index| match program.data[index].kind {
            DataType::Scalar(Scalar::Unsigned(size)) => SIZES.iter().position(|s| *s == size),
            _ => None,
        });
    let next = match (current, forward) {
        (Some(index), true) => (index + 1) % SIZES.len(),
        (Some(index), false) => (index + SIZES.len() - 1) % SIZES.len(),
        (None, true) => 0,
        (None, false) => SIZES.len() - 1,
    };
    DataType::Scalar(Scalar::Unsigned(SIZES[next]))
}

/// Returns the array type that Define array suggests at `address` (e.g. `u64[4]`).
///
/// The element is the scalar of the item at `address` or the element of an array there. When there
/// is no such item, the element is u8. The count is `length` divided by the element size, with a
/// minimum of 1. Without a `length`, the array runs to the next instruction or data item, the end
/// of the mapped region, or 4 KiB, whichever comes first.
pub fn suggested_array(program: &Program, address: u64, length: Option<u64>) -> String {
    use kirin_core::data::Scalar;
    let element = program
        .data
        .binary_search_by_key(&address, |d| d.address)
        .ok()
        .and_then(|index| match program.data[index].kind {
            DataType::Scalar(scalar) => Some(scalar),
            DataType::Array { element, .. } => Some(element),
            _ => None,
        })
        .unwrap_or(Scalar::Unsigned(1));
    let size = element.size(program.layout).max(1);
    let length = length.unwrap_or_else(|| {
        let next = program
            .instructions
            .iter()
            .map(|i| i.address)
            .chain(program.data.iter().map(|d| d.address))
            .filter(|start| *start > address)
            .min()
            .unwrap_or(u64::MAX);
        let end = program.mapped_end(address, false).unwrap_or(address);
        next.min(end).min(address.saturating_add(4096)) - address
    });

    format!("{element}[{}]", (length / size).max(1))
}

/// Returns the code ranges reachable from `start` for a disassemble command at the cursor.
///
/// The ranges come from `kirin_analysis::Engine::reachable_code`. If `into_code` is true, the walk
/// continues through instructions that are already decoded.
///
/// # Errors
///
/// Returns the engine's message when the walk fails (e.g. when `start` is not mapped or no
/// instruction decodes there).
pub fn reachable_code(
    source: &Path,
    program: &Program,
    start: u64,
    into_code: bool,
) -> Result<Vec<Range<u64>>, String> {
    kirin_analysis::Engine::discover()
        .reachable_code(
            source,
            program,
            start,
            into_code,
            &kirin_analysis::Cancellation::default(),
        )
        .map_err(|e| e.to_string())
}

//
// MARK: Requests
//
/// Request to compose classified programs from a baseline and user knowledge.
///
/// Clones share one cancellation flag, so cancelling a clone stops composition in every clone.
#[derive(Clone, Default)]
pub struct ClassificationRequest {
    cancellation: kirin_analysis::Cancellation,
}

impl ClassificationRequest {
    /// Cancels the composition that this request runs and any engine decoding in progress.
    pub fn cancel(&self) {
        self.cancellation.cancel();
    }

    /// Composes the program that `knowledge` describes over `baseline`.
    ///
    /// Returns the composed program and its notes (e.g. saved items that were suspended or
    /// decoding diagnostics). `source` is the original file, which decoding saved
    /// code requires.
    ///
    /// # Errors
    ///
    /// Returns an error in these cases:
    ///
    /// - Composition is cancelled.
    /// - The memory layout cannot be applied.
    /// - Decoding saved code fails.
    /// - `source` is `None`, and saved code must be decoded.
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
            |program, ranges| {
                let source = source.ok_or("Disassembly requires the original binary")?;
                kirin_analysis::Engine::discover()
                    .decode_ranges(source, program, ranges, &self.cancellation)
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
    mut decode: impl FnMut(&mut Program, &[Range<u64>]) -> Result<Vec<String>, String>,
    cancelled: impl Fn() -> bool,
) -> Result<(Program, Vec<String>), String> {
    let ranges = knowledge.classifications(baseline)?;
    let mut program = mapped.unwrap_or(baseline).clone();
    program.types = knowledge.types(baseline);
    let mut notes = Vec::new();

    // Every classified range is cleared before decoding, so that the order of the ranges does not
    // change the result of decoding.
    for entry in ranges {
        if cancelled() {
            return Err("Classification cancelled".into());
        }
        clear(&mut program, &entry.range)?;

        // A function cannot begin on bytes that the user declared to be something else.
        if entry.classification != Classification::Code {
            program
                .functions
                .retain(|f| !entry.range.contains(&f.start));
        }
    }

    // Function edits are applied before decoding so that saved code inside a user's function gets
    // its blocks.
    crate::knowledge::apply_function_edits(&mut program, knowledge.function_edits(baseline)?);

    // Saved code is decoded in one engine request. On Unix, each request runs in a forked
    // child, so one request for all the ranges avoids repeating that cost.
    let mut code = Vec::new();
    for entry in ranges {
        if entry.classification != Classification::Code {
            continue;
        }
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
        code.push(entry.range.clone());
    }
    if cancelled() {
        return Err("Classification cancelled".into());
    }
    if !code.is_empty() {
        notes.extend(decode(&mut program, &code)?);
    }
    let mut defined = false;

    for entry in ranges {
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
        std::sync::Arc::make_mut(&mut program.data).sort_by_key(|data| data.address);
    }
    if cancelled() {
        return Err("Classification cancelled".into());
    }
    program.check().map_err(str::to_owned)?;
    Ok((program, notes))
}

/// Tiles `bytes` with items of one type.
///
/// A trailing partial item stays undefined.
fn define(program: &mut Program, start: u64, bytes: &[u8], kind: DataType) {
    let layout = program.layout;
    let unit = kind.unit(layout, &program.types);

    // Nothing is defined for a user type that lost its size because it was deleted or is now
    // opaque.
    if unit.is_none() && matches!(kind, DataType::Typed { .. }) {
        return;
    }

    let unit = unit
        .and_then(|unit| usize::try_from(unit).ok())
        .unwrap_or(bytes.len());
    if unit == 0 {
        return;
    }

    for (index, bytes) in bytes.chunks_exact(unit).enumerate() {
        let address = start + (index * unit) as u64;

        // Code decoded for an adjacent saved range can extend into these bytes. When an
        // instruction already covers `address`, no overlapping item is defined.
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
        // When a loader symbol exists at the address, its name replaces the generated label.
        let label =
            symbol_name(program, address).map_or_else(|| kind.label(address), str::to_owned);
        let display = kind.display(bytes, layout, &program.types);
        std::sync::Arc::make_mut(&mut program.data).push(DefinedData {
            address,
            bytes: bytes.to_vec(),
            label,
            display,
            kind,
        });
    }
}

// Returns the first non-empty loader symbol name at `address`. The symbols are searched by address,
// so they must be sorted.
fn symbol_name(program: &Program, address: u64) -> Option<&str> {
    let symbols = &program.evidence.symbols;
    let first = symbols.partition_point(|symbol| symbol.address < address);
    symbols[first..]
        .iter()
        .take_while(|symbol| symbol.address == address)
        .find(|symbol| !symbol.name.is_empty())
        .map(|symbol| symbol.name.as_str())
}

/// Returns the range that a new item of `kind` would occupy at `address`.
///
/// A string extends through its terminator. Without a terminator nearby, the caller must select the
/// range.
///
/// # Errors
///
/// Returns an error in these cases:
///
/// - The address is not mapped.
/// - A string has no text or terminator at the address.
/// - The type has no size.
/// - The range would overflow the address space.
pub fn item_range(program: &Program, address: u64, kind: DataType) -> Result<Range<u64>, String> {
    let end = match kind {
        DataType::String(encoding) => {
            let limit = program
                .mapped_end(address, false)
                .ok_or("Address is not mapped")?
                .min(address.saturating_add(kirin_core::data::STRING_SCAN_BYTES));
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
            .checked_add(
                kind.unit(program.layout, &program.types)
                    .ok_or("Type is too large")?,
            )
            .ok_or("Address overflow")?,
    };

    Ok(address..end)
}

/// Checks that the objects overlapping `range` can be cleared.
///
/// Marking a range as undefined or as data clears those objects first.
///
/// # Errors
///
/// Returns an error when the memory of `program` does not cover the bytes of an overlapping
/// object.
pub fn validate_clear(program: &Program, range: &Range<u64>) -> Result<(), String> {
    let overlaps = |start: u64, length: usize| {
        start < range.end && start.saturating_add(length as u64) > range.start
    };

    // Composing reads the bytes of a range from the memory of the program. If no memory block
    // contains an object, the change is refused until the binary is reopened.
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
    std::sync::Arc::make_mut(&mut program.data).retain(|d| !overlaps(d.address, d.bytes.len()));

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
    use crate::program_view::linear::Listing;
    use kirin_core::program::MemoryBlock;
    #[test]
    fn define_cycles_integer_sizes_and_arrays_fill_to_the_next_item() {
        use kirin_core::data::Scalar;
        let mut program = kirin_core::program::sample();
        let unsigned = |size| DataType::Scalar(Scalar::Unsigned(size));
        assert_eq!(cycled_integer(&program, 0x2000, true), unsigned(1));
        assert_eq!(cycled_integer(&program, 0x2000, false), unsigned(8));
        std::sync::Arc::make_mut(&mut program.data)[0].kind = unsigned(4);
        assert_eq!(cycled_integer(&program, 0x2000, true), unsigned(8));
        assert_eq!(cycled_integer(&program, 0x2000, false), unsigned(2));
        std::sync::Arc::make_mut(&mut program.data)[0].kind = unsigned(8);
        assert_eq!(cycled_integer(&program, 0x2000, true), unsigned(1));
        assert_eq!(suggested_array(&program, 0x2000, Some(32)), "u64[4]");
        assert_eq!(suggested_array(&program, 0x1fff, Some(3)), "u8[3]");
    }

    struct Database(std::path::PathBuf);
    impl Drop for Database {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    fn fixture() -> (Program, Knowledge, Database) {
        let mut program = kirin_core::program::sample();
        program.memory = program
            .instructions
            .iter()
            .map(|i| (i.address, i.bytes.to_vec()))
            .chain(program.data.iter().map(|d| (d.address, d.bytes.clone())))
            .map(|(start, bytes)| MemoryBlock {
                start,
                length: bytes.len() as u64,
                file_offset: 0,
                source: None,
                bytes: bytes.into(),
            })
            .collect();

        program.memory.sort_by_key(|block| block.start);
        let database = Database(
            std::env::temp_dir().join(format!("kirin-compose-{}.kirin", crate::scratch::unique())),
        );
        let knowledge = Knowledge::load_at(&program, None, database.0.clone()).unwrap();

        (program, knowledge, database)
    }

    #[test]
    fn prepared_views_reuse_annotations_and_follow_classification_undo_redo() {
        use crate::{knowledge::Property, program_view::ProgramView};
        use kirin_core::data::Scalar;
        use std::sync::Arc;
        let (program, knowledge, _database) = fixture();
        let baseline = ProgramView::new(program).unwrap();
        let request = ClassificationRequest::default();
        let prepare = |knowledge: &Knowledge, previous: Option<&Arc<Prepared>>, revision| {
            request
                .prepare(None, &baseline, vec![], knowledge, previous, Some(revision))
                .unwrap()
        };
        let initial = prepare(&knowledge, None, 1);
        assert!(Arc::ptr_eq(&initial.view.program, &baseline.program));
        let classified = knowledge
            .classify(
                knowledge.revision(),
                &baseline.program,
                0x1000..0x1001,
                Some(Classification::Data(DataType::Scalar(Scalar::Unsigned(1)))),
            )
            .unwrap();
        let data = prepare(&classified, Some(&initial), 2);
        assert_eq!(data.view.program.data_at(0x1000).unwrap().bytes, [0x55]);
        assert_eq!(data.view.program.revision, 2);
        let annotated = classified
            .edit(
                classified.revision(),
                &baseline.program,
                baseline.program.location(0x1000),
                Property::Comment,
                "Retained byte".into(),
            )
            .unwrap();
        let same = prepare(&annotated, Some(&data), 3);
        assert!(Arc::ptr_eq(&data, &same));
        let undo_comment = annotated.undo(annotated.revision()).unwrap();
        let undo_data = undo_comment.undo(undo_comment.revision()).unwrap();
        let restored = prepare(&undo_data, Some(&data), 4);
        assert!(Arc::ptr_eq(&restored.view.program, &baseline.program));
        let redo_data = undo_data.redo(undo_data.revision()).unwrap();
        let redone = prepare(&redo_data, Some(&restored), 5);
        assert_eq!(redone.view.program.data_at(0x1000).unwrap().bytes, [0x55]);
        assert_eq!(redone.view.program.revision, 5);
        request.cancel();
        assert!(
            request
                .prepare(None, &baseline, vec![], &redo_data, Some(&redone), Some(6))
                .is_err()
        );
    }

    #[test]
    fn named_instructions_get_label_rows_without_composing_again() {
        use crate::program_view::linear::Row;
        use crate::{knowledge::Property, program_view::ProgramView};
        use kirin_core::data::Scalar;
        let (program, knowledge, _database) = fixture();
        let baseline = ProgramView::new(program).unwrap();
        let request = ClassificationRequest::default();
        let classified = knowledge
            .classify(
                knowledge.revision(),
                &baseline.program,
                0x1000..0x1001,
                Some(Classification::Data(DataType::Scalar(Scalar::Unsigned(1)))),
            )
            .unwrap();
        let data = request
            .prepare(None, &baseline, vec![], &classified, None, Some(1))
            .unwrap();
        let listing = &data.view.listing;
        let address = data
            .view
            .program
            .instructions
            .iter()
            .map(|instruction| instruction.address)
            .find(|address| {
                let row = listing.row_for_address(*address).unwrap();
                matches!(listing.row(row - 1), Some(Row::Instruction { .. }))
            })
            .unwrap();
        let named = classified
            .edit(
                classified.revision(),
                &baseline.program,
                baseline.program.location(address),
                Property::Name,
                "setup".into(),
            )
            .unwrap();
        let labeled = request
            .prepare(None, &baseline, vec![], &named, Some(&data), Some(2))
            .unwrap();
        let listing = &labeled.view.listing;
        let row = listing.row_for_address(address).unwrap();
        assert_eq!(listing.row(row - 1), Some(Row::Label { address }));
        assert_eq!(labeled.view.program.revision, data.view.program.revision);
    }

    #[test]
    fn debug_types_alone_publish_the_baseline_and_user_types_compose_over_them() {
        use crate::{knowledge::types::TypeEdit, program_view::ProgramView};
        use kirin_core::types::{DERIVED_BASE, DebugInfo, TypeDef, TypeId, TypeKind, TypeTable};
        use std::sync::Arc;
        let record = |name: &str| TypeDef {
            name: name.into(),
            kind: TypeKind::Opaque { size: None },
            comment: String::new(),
            provenance: Default::default(),
        };
        let (mut program, knowledge, _database) = fixture();
        let mut types = TypeTable::default();
        types.insert(TypeId(DERIVED_BASE), record("debug_record"));
        program.set_debug(Arc::new(DebugInfo {
            types,
            ..Default::default()
        }));
        let baseline = ProgramView::new(program).unwrap();
        let request = ClassificationRequest::default();

        // Without user knowledge, the baseline is published as it is, debug types included.
        let initial = request
            .prepare(None, &baseline, vec![], &knowledge, None, Some(1))
            .unwrap();
        assert!(Arc::ptr_eq(&initial.view.program, &baseline.program));
        assert!(initial.view.program.types.by_name("debug_record").is_some());

        let typed = knowledge
            .edit_types(
                knowledge.revision(),
                &baseline.program,
                "Add type",
                &[TypeEdit::Set(TypeId(1), record("user_record"))],
            )
            .unwrap();
        let composed = request
            .prepare(None, &baseline, vec![], &typed, Some(&initial), Some(2))
            .unwrap();
        let types = &composed.view.program.types;
        assert!(types.by_name("debug_record").is_some());
        assert!(types.by_name("user_record").is_some());
    }

    #[test]
    fn prepared_views_reject_reuse_for_types_functions_layout_and_other_baselines() {
        use crate::{
            knowledge::{FunctionEdit, types::TypeEdit},
            program_view::ProgramView,
        };

        use kirin_core::types::{TypeDef, TypeId, TypeKind};
        use std::sync::Arc;
        let (program, knowledge, _database) = fixture();
        let baseline = ProgramView::new(program).unwrap();
        let request = ClassificationRequest::default();
        let initial = request
            .prepare(None, &baseline, vec![], &knowledge, None, Some(1))
            .unwrap();
        let typed = knowledge
            .edit_types(
                knowledge.revision(),
                &baseline.program,
                "Add type",
                &[TypeEdit::Set(
                    TypeId(1),
                    TypeDef {
                        name: "T".into(),
                        kind: TypeKind::Opaque { size: None },
                        comment: String::new(),
                        provenance: Default::default(),
                    },
                )],
            )
            .unwrap();
        let types = request
            .prepare(None, &baseline, vec![], &typed, Some(&initial), Some(2))
            .unwrap();
        assert!(!Arc::ptr_eq(&initial, &types));
        assert!(!types.view.program.types.is_empty());
        let edited = typed
            .edit_function(
                typed.revision(),
                &baseline.program,
                0x1000,
                Some(FunctionEdit {
                    noreturn: Some(true),
                    ..Default::default()
                }),
                Default::default(),
                &[],
            )
            .unwrap();
        let functions = request
            .prepare(None, &baseline, vec![], &edited, Some(&types), Some(3))
            .unwrap();

        assert!(
            functions
                .view
                .program
                .functions
                .starting_at(0x1000)
                .unwrap()
                .noreturn
        );

        let mut layout = crate::memory::layout::Layout::from_program(&baseline.program);

        for block in &mut layout.blocks {
            block.backing = crate::memory::layout::Backing::Unavailable;
        }

        layout.blocks[0].name = "Renamed region".into();
        let mapped = edited
            .edit_memory_layout(edited.revision(), &baseline.program, None, Some(layout))
            .unwrap();
        let mapping = request
            .prepare(None, &baseline, vec![], &mapped, Some(&functions), Some(4))
            .unwrap();
        assert!(!Arc::ptr_eq(&functions, &mapping));
        assert!(
            mapping
                .view
                .program
                .regions
                .iter()
                .any(|r| r.name == "Renamed region")
        );

        // Two requests can share a revision, so a revision does not tell their baselines apart.
        let other = ProgramView::new((*baseline.program).clone()).unwrap();
        let reopened = request
            .prepare(None, &other, vec![], &knowledge, Some(&initial), Some(5))
            .unwrap();
        assert!(Arc::ptr_eq(&reopened.view.program, &other.program));
        assert!(!Arc::ptr_eq(&reopened, &initial));
    }

    #[test]
    fn function_edits_persist_compose_and_undo_in_one_step() {
        let (program, knowledge, database) = fixture();
        let first = program.functions[0].clone();
        let signature = kirin_core::types::Signature {
            ret: kirin_core::types::TypeExpr::Void,
            params: vec![],
            variadic: false,
        };
        let named = knowledge
            .edit_function(
                0,
                &program,
                first.start,
                Some(crate::knowledge::FunctionEdit {
                    noreturn: Some(true),
                    ..Default::default()
                }),
                crate::knowledge::Prototype {
                    name: Some("entry_point".into()),
                    signature: Some(Some(signature.clone())),
                },
                &[],
            )
            .unwrap();
        assert_eq!(named.undo_label(), Some("Edit function"));
        let reopened = Knowledge::load_at(&program, None, database.0.clone()).unwrap();
        let composed = without_engine(&program, &reopened);
        assert!(composed.functions[0].noreturn);
        assert_eq!(
            crate::symbols::name(&composed, Some(&reopened), first.start),
            Some("entry_point")
        );
        assert_eq!(
            reopened.signature(&program.location(first.start)),
            Some(signature)
        );

        let deleted = reopened
            .edit_function(
                reopened.revision(),
                &program,
                first.start,
                Some(crate::knowledge::FunctionEdit {
                    deleted: true,
                    ..Default::default()
                }),
                Default::default(),
                &[],
            )
            .unwrap();
        let composed = without_engine(&program, &deleted);
        assert!(!composed.functions.iter().any(|f| f.start == first.start));
        assert_eq!(composed.instructions.len(), program.instructions.len());

        // There is one undo per edit. The name and signature were undone with the first.
        let back = deleted.undo(deleted.revision()).unwrap();
        assert!(without_engine(&program, &back).functions[0].noreturn);
        let initial = back.undo(back.revision()).unwrap();
        assert!(!without_engine(&program, &initial).functions[0].noreturn);
        assert_eq!(
            crate::symbols::user_name(&program, Some(&initial), first.start),
            None
        );
        assert_eq!(initial.signature(&program.location(first.start)), None);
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
                |program, ranges| {
                    decoded.extend_from_slice(ranges);
                    program.instructions.extend(
                        baseline
                            .instructions
                            .iter()
                            .filter(|i| ranges.iter().any(|range| range.contains(&i.address)))
                            .cloned(),
                    );
                    program.instructions.sort_by_key(|i| i.address);
                    Ok(Vec::new())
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
            |program, ranges| {
                calls.extend_from_slice(ranges);
                let [range] = ranges else {
                    panic!("one saved code range is decoded");
                };
                assert!(program.data.is_empty());
                let mut instruction = baseline.instructions[0].clone();
                instruction.address = range.start;
                instruction.bytes = [baseline.byte_at(range.start).unwrap()].into();
                program.instructions.push(instruction);
                program.instructions.sort_by_key(|i| i.address);
                Ok(vec!["decoder diagnostic".into()])
            },
            || false,
        )
        .unwrap();

        assert_eq!(calls, vec![0x2000..0x2001]);
        assert_eq!(notes, ["decoder diagnostic"]);
        assert_eq!(composed.byte_at(0x2002), baseline.byte_at(0x2002));
        assert!(Listing::new(&composed).is_ok());
    }

    #[test]
    fn layout_removal_suspends_saved_code_and_undo_restores_intent() {
        let (baseline, knowledge, _database) = fixture();
        let code = knowledge
            .classify(0, &baseline, 0x1000..0x1001, Some(Classification::Code))
            .unwrap();
        let mut layout = crate::memory::layout::Layout::from_program(&baseline);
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
            |_, ranges| {
                assert_eq!(ranges, std::slice::from_ref(&(0x1000..0x1001)));
                decoded = true;
                Ok(Vec::new())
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

    /// Returns a fixture whose `.rodata` is fully backed. It contains a string, a pointer to
    /// `0x1009`, four u32 values, and a UTF-16 string, followed by zero fill.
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
            source: None,
            bytes: rodata.into(),
        });
        (program, knowledge, database)
    }

    #[test]
    fn typed_data_tiles_ranges_reads_backing_and_indexes_pointers() {
        use kirin_core::data::{DataType, Encoding, Scalar};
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
            pointer.iter().any(
                |r| r.source == 0x2010 && r.kind == kirin_core::program::ReferenceKind::Pointer
            )
        );
        assert_eq!(index.targets(&program, 0x2014)[0].target, 0x1009);
        assert!(index.targets(&program, 0x2018).is_empty());
        let rows = crate::reference_listing::rows(&program, &index, 0x2010, true, None);
        assert_eq!(rows[0].kind, "Pointer");
        assert_eq!(rows[0].instruction, "dat_2010: ptr");

        // Redefining inside a tiled range releases only the whole items that it touches.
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
        use crate::program_view::linear::Row;
        use kirin_core::data::{DataType, Scalar};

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
        let listing = Listing::new(&program).unwrap();
        let heading = listing.row_for_address(0x2018).unwrap();
        assert_eq!(listing.row_for_address(0x2020), Some(heading + 1));

        match listing.row(heading + 1).unwrap() {
            Row::Elements {
                address,
                length,
                values,
                ..
            } => {
                assert_eq!((address, length), (0x2018, 16));
                let values: Vec<_> = values.iter().map(|value| value.trim()).collect();
                assert_eq!(values, ["1", "2", "-2", "4"]);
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
        use crate::program_view::linear::Row;
        use kirin_core::data::{DataType, Scalar};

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
        let listing = Listing::new(&program).unwrap();
        let heading = listing.row_for_address(0x2010).unwrap();
        let first = heading + 1;
        assert_eq!(listing.row_for_address(0x2018), Some(first + 1));
        let Some(Row::Elements {
            first: index,
            target,
            ..
        }) = listing.row(first + 1)
        else {
            panic!()
        };

        assert_eq!(index, 1);

        // 0x2_0000_0001 is not mapped, so it is a value and not a reference.
        assert_eq!(target, Some(0x2_0000_0001));
        let index = crate::references::Index::new(&program);
        assert!(index.targets(&program, 0x2018).is_empty());
        assert_eq!(index.targets(&program, 0x2010)[0].target, 0x1009);
        let text = crate::program_view::linear::text::selection_parts(
            &program,
            &listing.row(first).unwrap(),
            None,
            false,
        );

        assert!(
            text[1].as_ref().unwrap().contains("; → loc_1009"),
            "{text:?}"
        );
    }
}
