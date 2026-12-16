//! Creating, deleting, and editing functions.
//!
//! Create function is bound to P.
//!
//! Kirin saves each edit as one project assertion that can be undone. The edit is layered over the
//! results of analysis.

mod form;

pub use form::edit;

use std::path::PathBuf;
use std::sync::Arc;

use crate::state::App;
use crate::widgets::notifications::Tone;
use kirin_app::commands;
use kirin_app::context::ProgramContext;
use kirin_app::knowledge::{FunctionEdit, Knowledge, Prototype};
use zgui::prelude::*;

/// Returns the knowledge of the project if it can accept an edit now. Otherwise, shows a toast and
/// returns `None`.
pub(crate) fn document(context: &ProgramContext, at: Option<WindowId>) -> Option<Arc<Knowledge>> {
    let app = App::get();
    let document = crate::project::knowledge::document(&context.program.image);
    if document.is_none() {
        app.notifications
            .show(at, Tone::Warning, tr!("project-busy"));
    }
    document
}

/// Runs `work` on a worker and reports its error as a toast in `at`.
pub(crate) fn commit(
    image: String,
    at: Option<WindowId>,
    work: impl FnOnce() -> Result<Knowledge, String> + Send + 'static,
) {
    let app = App::get();
    let edit = crate::project::knowledge::edit(&image, work);
    zgui::reactive::spawn_detached(async move {
        if let Err(error) = edit.await {
            app.notifications.show(at, Tone::Error, error);
        }
    });
}

/// Creates a function at the cursor.
///
/// Undecoded bytes are disassembled in the same step along the flow from the cursor. The function
/// ends after its last reachable instruction, and reachability stops at the next function.
///
/// `source` is the file the engine reads, and `at` is the target window for toasts.
pub fn create(context: ProgramContext, source: Option<PathBuf>, at: Option<WindowId>) {
    let app = App::get();
    let program = Arc::clone(&context.program);
    let start =
        kirin_app::program_view::linear::cursor::item_span(&program, context.address()).start;
    if program.functions.starting_at(start).is_some() {
        app.notifications.show(
            at,
            Tone::Info,
            tr!("form-function-exists", address = format!("0x{start:x}")),
        );
        return;
    }
    if program.data_at(start).is_some_and(|d| d.address == start) {
        let text = match app.keymap.label(&commands::UNDEFINE.id) {
            Some(key) => tr!("form-function-on-data-key", key = key),
            None => tr!("form-function-on-data"),
        };
        app.notifications.show(at, Tone::Error, text);
        return;
    }
    let Some(document) = document(&context, at) else {
        return;
    };
    let Some(source) = source else {
        app.notifications
            .show(at, Tone::Error, tr!("binary-unavailable"));
        return;
    };
    // In images whose functions have ISA modes, the new function inherits the mode of the function
    // containing `start`.
    let isa = program.function_at(start).and_then(|f| f.isa.clone());
    let decoded = program
        .instructions
        .binary_search_by_key(&start, |i| i.address)
        .is_ok();
    commit(program.image.clone(), at, move || {
        let reach = kirin_app::classification::reachable_code(&source, &program, start, decoded)?;
        let end = reach.iter().map(|r| r.end).max().unwrap_or(start + 1);
        let code = if decoded { vec![] } else { reach };
        for range in &code {
            kirin_app::classification::validate_decode(&source, &program, range.clone())?;
        }
        document.edit_function(
            document.revision(),
            &program,
            start,
            Some(FunctionEdit {
                end: Some(end),
                isa,
                ..Default::default()
            }),
            Prototype::default(),
            &code,
        )
    });
}

/// Deletes the function at the cursor. Its code is kept.
pub fn delete(context: ProgramContext, at: Option<WindowId>) {
    let app = App::get();
    let program = Arc::clone(&context.program);
    let Some(start) = program.function_at(context.address()).map(|f| f.start) else {
        app.notifications
            .show(at, Tone::Info, tr!("not-in-function"));
        return;
    };
    let Some(document) = document(&context, at) else {
        return;
    };
    commit(program.image.clone(), at, move || {
        document.edit_function(
            document.revision(),
            &program,
            start,
            Some(FunctionEdit {
                deleted: true,
                ..Default::default()
            }),
            Prototype::default(),
            &[],
        )
    });
}
