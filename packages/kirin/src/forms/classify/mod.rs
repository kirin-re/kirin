//! The user can make classification edits (disassembling, defining data, and undefining, for
//! example).
//!
//! The edits act on the selection of the program view, or on the item under the cursor when nothing
//! is selected. Each edit is made against a specific program and project revision, and it can be
//! undone.

mod confirm;
mod type_form;

pub use type_form::change_type;

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::state::App;
use crate::widgets::alerts::Tone;
use kirin_app::context::ProgramContext;
use kirin_app::knowledge::{Classification, Knowledge};
use kirin_core::program::Program;
use zgui::prelude::*;

/// Returns the ranges to which an edit applies, which are the selection or the item at the cursor.
///
/// Without a selection, the range covers the item at the cursor. Typed data spans the size of its
/// type, and a string extends to its terminator.
pub fn target_ranges(
    context: &ProgramContext,
    kind: Option<Classification>,
) -> Result<Vec<Range<u64>>, String> {
    if let Some(ranges) = context.selection.byte_ranges() {
        return Ok(ranges);
    }
    let address = context.address();
    match kind {
        Some(Classification::Data(data)) => {
            kirin_app::classification::item_range(&context.program, address, data)
                .map(|range| vec![range])
        }
        _ => Ok(vec![kirin_app::program_view::linear::cursor::item_span(
            &context.program,
            address,
        )]),
    }
}

/// Returns `true` if any of `ranges` overlaps a manual classification.
///
/// Restoring automatic analysis there would change those bytes.
pub fn has_override(context: &ProgramContext, ranges: &[Range<u64>]) -> bool {
    crate::project::knowledge::snapshot(&context.program.image).is_some_and(|document| {
        document
            .classifications(&context.program)
            .is_ok_and(|classified| {
                classified.iter().any(|item| {
                    ranges
                        .iter()
                        .any(|range| item.range.start < range.end && range.start < item.range.end)
                })
            })
    })
}

/// Returns the number of decoded instructions that overlap `ranges`. Defining data over them
/// removes them.
fn instructions_in(program: &Program, ranges: &[Range<u64>]) -> usize {
    ranges
        .iter()
        .map(|range| {
            let first = program
                .instructions
                .partition_point(|i| i.address.saturating_add(i.bytes.len() as u64) <= range.start);
            program.instructions[first..]
                .iter()
                .take_while(|i| i.address < range.end)
                .count()
        })
        .sum()
}

/// Applies `kind` to the target ranges, or restores automatic analysis if `kind` is `None`.
///
/// Disassembling at an unclassified cursor starts automatic analysis there, which decodes the code
/// reachable from it. Defining data over decoded instructions waits for confirmation first.
///
/// Problems are reported as toasts in `at`. A successful edit is shown in the listing and can be
/// undone. `source` is the file that the engine reads, which disassembly needs.
pub fn apply_to_selection(
    context: ProgramContext,
    kind: Option<Classification>,
    source: Option<PathBuf>,
    at: Option<WindowId>,
) {
    let app = App::get();
    let Some(document) = crate::project::knowledge::document(&context.program.image) else {
        app.toasts.show(
            at,
            Tone::Warning,
            "Project knowledge is busy or unavailable.",
        );
        return;
    };
    // Disassembling at a cursor seeds automatic analysis there, which follows the flow from it. A
    // selection is disassembled linearly instead.
    if kind == Some(Classification::Code)
        && !context.selection.is_range()
        && kirin_app::program_view::linear::cursor::item_at(&context.program, context.address())
            .is_none()
    {
        return seed(context, document, None, at);
    }
    let ranges = match target_ranges(&context, kind) {
        Ok(ranges) => ranges,
        Err(error) => {
            app.toasts.show(at, Tone::Error, error);
            return;
        }
    };
    if kind.is_none() && !has_override(&context, &ranges) {
        app.toasts.show(
            at,
            Tone::Info,
            "These bytes already use automatic analysis.",
        );
        return;
    }
    let replaced = match kind {
        Some(Classification::Data(_)) => instructions_in(&context.program, &ranges),
        _ => 0,
    };
    let edit = Edit {
        document,
        context,
        kind,
        source,
        ranges,
    };
    if replaced == 0 {
        edit.commit(at);
    } else {
        confirm::replace_code(at, replaced, move || edit.commit(at));
    }
}

/// Starts automatic analysis at the cursor with the instruction set `isa` on ARM images.
///
/// Analysis starts at the cursor as it would at an entry point. It follows the flow from there and
/// adds a function for each call.
pub fn seed(
    context: ProgramContext,
    document: Arc<Knowledge>,
    isa: Option<String>,
    at: Option<WindowId>,
) {
    let address = context.address();
    let program = context.program;
    crate::forms::function::commit(program.image.clone(), at, move || {
        document.add_seed(document.revision(), &program, address, isa)
    });
}

/// Classification edit that may wait for a confirmation before it is committed.
#[derive(Clone)]
struct Edit {
    document: Arc<Knowledge>,
    context: ProgramContext,
    kind: Option<Classification>,
    source: Option<PathBuf>,
    ranges: Vec<Range<u64>>,
}

impl Edit {
    fn commit(self, at: Option<WindowId>) {
        let Edit {
            document,
            context,
            kind,
            source,
            ranges,
        } = self;
        let program = context.program;
        crate::forms::function::commit(program.image.clone(), at, move || {
            apply(&document, &program, source.as_deref(), &ranges, kind)
        });
    }
}

/// Validates `ranges` for `kind` and classifies them as one undo step.
fn apply(
    document: &Knowledge,
    program: &Program,
    source: Option<&Path>,
    ranges: &[Range<u64>],
    kind: Option<Classification>,
) -> Result<Knowledge, String> {
    for range in ranges {
        match kind {
            Some(Classification::Code) => {
                let source = source.ok_or("Disassembly requires the original binary")?;
                kirin_app::classification::validate_decode(source, program, range.clone())?;
            }
            Some(Classification::Undefined | Classification::Data(_)) => {
                kirin_app::classification::validate_clear(program, range)?;
            }
            None => {}
        }
    }
    document.classify_ranges(document.revision(), program, ranges, kind)
}
