//! Reads the project knowledge that type edits go to, checks whether it can accept an edit, commits
//! edits on a worker and undoes them, all through `crate::project::knowledge`.

use std::sync::Arc;

use crate::project::knowledge;
use crate::state::App;
use crate::state::tasks;
use kirin_app::context::ProgramContext;
use kirin_app::knowledge::{Knowledge, types::TypeEdit};
use kirin_core::program::Program;
use zgui::prelude::*;

/// Returns the knowledge of the project holding `image`. This read is tracked.
pub fn snapshot(app: App, image: &str) -> Option<Arc<Knowledge>> {
    app.hub.knowledge(image)
}

/// Returns the knowledge of the project holding `image` without tracking.
pub fn snapshot_untracked(image: &str) -> Option<Arc<Knowledge>> {
    knowledge::snapshot(image)
}

/// Returns true if the project holding `image` can accept an edit now. This read is tracked.
pub fn ready(image: &str) -> bool {
    knowledge::ready(image)
}

/// Returns true if the project holding `image` can accept an edit now, without tracking.
pub fn ready_now(image: &str) -> bool {
    knowledge::ready_now(image)
}

/// Returns the program that edits are applied over. This read is tracked.
///
/// This is the image's latest baseline, or `opened`, the program its views opened with. A baseline
/// only counts once background work has replaced `opened`.
pub fn program(app: App, opened: &Arc<Program>) -> Arc<Program> {
    app.hub.baselines.with(|b| {
        b.get(&opened.image)
            .map_or_else(|| Arc::clone(opened), |b| Arc::clone(&b.view.program))
    })
}

/// Returns the program that edits are applied over, without tracking.
pub fn program_untracked(app: App, opened: &Arc<Program>) -> Arc<Program> {
    app.hub.baselines.with_untracked(|b| {
        b.get(&opened.image)
            .map_or_else(|| Arc::clone(opened), |b| Arc::clone(&b.view.program))
    })
}

/// Applies `edits` as one transaction on the project holding `program`.
///
/// `label` names the undo step, and `done` receives the error, if any.
/// `done` runs even when the window that asked has closed meanwhile.
pub fn commit(
    program: Arc<Program>,
    label: String,
    edits: Vec<TypeEdit>,
    done: impl FnOnce(Option<String>) + 'static,
) {
    let image = program.image.clone();
    let Some(document) = knowledge::document(&image) else {
        done(Some("The project is busy or its program is closed.".into()));
        return;
    };
    let revision = document.revision();
    let edit = knowledge::commit(&image, move || {
        document.edit_types(revision, &program, &label, &edits)
    });
    tasks::run(async move { done(edit.await.err()) });
}

/// Undoes the project's last edit, the same as Edit ▸ Undo.
pub fn undo(context: &ProgramContext) {
    knowledge::undo(context);
}
