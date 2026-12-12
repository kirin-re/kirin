//! Finds the program that type edits apply over, and commits type edits through
//! `crate::project::knowledge`.

use std::future::Future;
use std::sync::Arc;

use crate::project::knowledge;
use crate::state::App;
use kirin_app::knowledge::types::TypeEdit;
use kirin_core::program::Program;
use zgui::prelude::*;

/// Returns the program that edits are applied over. This read is tracked.
///
/// This is the image's latest baseline, or `opened`, the program its views opened with. A baseline
/// only counts once background work has replaced `opened`.
pub fn program(opened: &Arc<Program>) -> Arc<Program> {
    let app = App::get();
    app.hub.baselines.with(|b| {
        b.get(&opened.image)
            .map_or_else(|| Arc::clone(opened), |b| Arc::clone(&b.view.program))
    })
}

/// Returns the program that edits are applied over, without tracking.
pub fn program_untracked(opened: &Arc<Program>) -> Arc<Program> {
    let app = App::get();
    app.hub.baselines.with_untracked(|b| {
        b.get(&opened.image)
            .map_or_else(|| Arc::clone(opened), |b| Arc::clone(&b.view.program))
    })
}

/// Applies `edits` as one transaction on the project holding `program`, labelled `label` for undo.
///
/// The edit finishes even if the caller stops awaiting, such as when its window closes.
///
/// # Errors
///
/// Resolves to the error of the edit, or a refusal when the project cannot take an edit now.
pub fn commit(
    program: Arc<Program>,
    label: String,
    edits: Vec<TypeEdit>,
) -> impl Future<Output = Result<(), String>> + 'static {
    let image = program.image.clone();
    let edit = knowledge::document(&image).map(|document| {
        let revision = document.revision();
        knowledge::edit(&image, move || {
            document.edit_types(revision, &program, &label, &edits)
        })
    });
    async move {
        match edit {
            Some(edit) => edit.await,
            None => Err("The project is busy or its program is closed.".into()),
        }
    }
}
