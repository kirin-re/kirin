//! Runs knowledge edits from forms on a worker, and finds the file the engine reads for a program.
//!
//! An edit marks its project busy while it runs, so a second edit waits for it. When the edit
//! finishes, the new knowledge is published.

use crate::state::App;
use kirin_app::context::ProgramContext;
use kirin_app::knowledge::Knowledge;

/// The result of a knowledge edit: the next document, or the reason there is none.
pub type Edited = Result<Knowledge, String>;

/// Runs `work` on a worker with the project marked busy, then publishes the result.
///
/// `done` is called with the error, if there was one. The edit finishes even if the window that
/// asked for it closes.
pub fn commit(
    image: String,
    work: impl FnOnce() -> Edited + Send + 'static,
    done: impl FnOnce(Option<String>) + 'static,
) {
    let edit = crate::project::knowledge::commit(&image, work);
    zgui::reactive::spawn_detached(async move {
        done(edit.await.err());
    });
}

/// Applies type edits as one undo step labelled `label`.
///
/// The edit goes through the Types window's own commit, against the program it edits. Then it
/// calls `done` with the error, if any.
pub fn commit_types(
    app: App,
    context: &ProgramContext,
    label: String,
    edits: Vec<kirin_app::knowledge::types::TypeEdit>,
    done: impl FnOnce(Option<String>) + 'static,
) {
    let program = crate::windows::types::edit_program(app, &context.program);
    crate::windows::types::commit(app, program, label, edits, done);
}

/// Returns the file the program's engine reads, once known.
pub fn source(app: App, context: &ProgramContext) -> Option<std::path::PathBuf> {
    crate::analysis::decode::source(&context.program.image)
        .or_else(|| crate::panels::program::source(app, context.source))
}
