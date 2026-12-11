//! Classification edits, such as disassembling, defining data and undefining.
//!
//! They act on the program view's selection, or on the item under the cursor when nothing is
//! selected. Each edit records the program and project revision it was made against, and can be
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
use kirin_core::data::DataType;
use kirin_core::program::Program;
use zgui::prelude::*;

/// Returns the ranges an edit applies to: the selection, or the item at the cursor.
///
/// Data placed at a cursor takes its type's own size. Strings run to their terminator.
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

/// Returns true if any of `ranges` overlaps a manual classification.
///
/// Restoring the automatic interpretation would change something there.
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

/// Returns how many decoded instructions `ranges` cover, which defining data there would remove.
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

/// Applies `kind` to the selection at once, or with `None` restores automatic analysis.
///
/// Problems are reported as toasts in `at`. Success shows in the listing and can be undone.
/// Disassembling at an unclassified cursor decodes the code reachable from it. Defining data over
/// instructions asks first. `source` is the file the engine reads, needed to disassemble.
pub fn apply_to_selection(
    app: App,
    context: ProgramContext,
    kind: Option<Classification>,
    source: Option<PathBuf>,
    at: Option<WindowId>,
) {
    let Some(document) = crate::project::knowledge::document(&context.program.image) else {
        app.toasts.show(
            at,
            Tone::Warning,
            "Project knowledge is busy or unavailable.",
        );
        return;
    };
    // Disassembling at a cursor on unclassified bytes follows the flow from there, and
    // automatic analysis grows from it: a seed. A selection is disassembled linearly, as
    // selected.
    if kind == Some(Classification::Code)
        && !context.selection.is_range()
        && kirin_app::program_view::linear::cursor::item_at(&context.program, context.address())
            .is_none()
    {
        return seed(app, context, document, None, at);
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
        edit.commit(app, at);
    } else {
        confirm::replace_code(at, replaced, move || edit.commit(app, at));
    }
}

/// Defines data of a preset type at the selection.
pub fn define(app: App, context: ProgramContext, kind: DataType, at: Option<WindowId>) {
    apply_to_selection(app, context, Some(Classification::Data(kind)), None, at);
}

/// Starts automatic analysis at the cursor, in the chosen `isa` on ARM images.
///
/// Analysis follows the flow from there and adds functions at its calls, as from an entry
/// point.
pub fn seed(
    app: App,
    context: ProgramContext,
    document: Arc<Knowledge>,
    isa: Option<String>,
    at: Option<WindowId>,
) {
    let address = context.address();
    let program = context.program;
    crate::forms::function::commit(app, program.image.clone(), at, move || {
        document.add_seed(document.revision(), &program, address, isa)
    });
}

/// One classification edit, kept while its confirmation is asked.
#[derive(Clone)]
struct Edit {
    document: Arc<Knowledge>,
    context: ProgramContext,
    kind: Option<Classification>,
    source: Option<PathBuf>,
    ranges: Vec<Range<u64>>,
}

impl Edit {
    fn commit(self, app: App, at: Option<WindowId>) {
        let Edit {
            document,
            context,
            kind,
            source,
            ranges,
        } = self;
        let program = context.program;
        crate::forms::function::commit(app, program.image.clone(), at, move || {
            apply(&document, &program, source.as_deref(), &ranges, kind)
        });
    }
}

/// Validates `ranges` for `kind` and classifies them, as one undo step.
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
                kirin_app::classification::validate_undefine(program, range.clone())?;
            }
            None => {}
        }
    }
    document.classify_ranges(document.revision(), program, ranges, kind)
}
