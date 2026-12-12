//! Type edits of the Types window.
//!
//! The Types window finds the program over which type edits apply and commits type edits through
//! `crate::project::knowledge`.

use kirin_app::knowledge::action::Action;
use std::future::Future;
use std::sync::Arc;

use crate::project::knowledge;
use crate::state::App;
use kirin_app::knowledge::types::TypeEdit;
use kirin_core::program::Program;
use zgui::prelude::*;

/// Returns the program over which edits apply. The read is tracked.
///
/// That program is the baseline analysis last published for the image. Until analysis publishes
/// one, the function returns `opened`, the program with which the views of the image were opened.
pub fn program(opened: &Arc<Program>) -> Arc<Program> {
    let app = App::get();
    app.hub.baselines.with(|b| {
        b.get(&opened.image)
            .map_or_else(|| Arc::clone(opened), |b| Arc::clone(&b.view.program))
    })
}

/// Returns the program over which edits apply without tracking.
pub fn program_untracked(opened: &Arc<Program>) -> Arc<Program> {
    let app = App::get();
    app.hub.baselines.with_untracked(|b| {
        b.get(&opened.image)
            .map_or_else(|| Arc::clone(opened), |b| Arc::clone(&b.view.program))
    })
}

/// Applies `edits` as one transaction on the project of `program`. The undo step is `action`.
///
/// The edit finishes even if the caller stops awaiting (e.g. when its window closes).
///
/// # Errors
///
/// Resolves to an error in these cases:
///
/// - The edit fails.
/// - The project is busy or its program is closed, so nothing is applied.
pub fn commit(
    program: Arc<Program>,
    action: Action,
    edits: Vec<TypeEdit>,
) -> impl Future<Output = Result<(), String>> + 'static {
    let image = program.image.clone();
    let edit = knowledge::document(&image).map(|document| {
        let revision = document.revision();
        knowledge::edit(&image, move || {
            document.edit_types(revision, &program, action, &edits)
        })
    });
    async move {
        match edit {
            Some(edit) => edit.await,
            None => Err(tr!("types-project-busy-or-closed")),
        }
    }
}
