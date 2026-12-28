//! Opening projects and editing their knowledge.
//!
//! Projects are stored in `app.hub.projects`, where code for any image of a project reads them.
//! Each edit runs on a worker against the current revision of the knowledge. The project is marked
//! busy until the edit finishes. A successful edit replaces the knowledge of the project,
//! and every view, panel, and menu that reads it then updates.
//!
//! Functions here read without tracking unless their documentation says otherwise, so they are safe
//! in listeners. Tracked code should read `app.hub.projects` or
//! [`crate::state::hub::Hub::knowledge`].

use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;

use crate::state::hub::{Project, ProjectStatus, WindowKey};
use kirin_app::context::ProgramContext;
use kirin_app::knowledge::Knowledge;
use kirin_app::project::ProjectProgram;
use kirin_core::program::Program;
use zgui::prelude::*;

use crate::state::App;
use crate::state::tasks;

fn hub() -> crate::state::hub::Hub {
    App::get().hub
}

/// Returns the knowledge of the project that contains `image`.
pub fn snapshot(program_id: &str) -> Option<Arc<Knowledge>> {
    hub()
        .projects
        .with_untracked(|p| p.get(program_id).and_then(|s| s.document.clone()))
}

/// Returns `true` if the project that contains `image` can accept an edit now. This read is
/// tracked.
///
/// A project accepts edits once its knowledge has loaded and all of these conditions hold:
///
/// - Nothing is being saved into it.
/// - It has no error.
/// - Kirin is not quitting.
pub fn ready(program_id: &str) -> bool {
    if crate::project::cleanup::quitting() {
        return false;
    }
    hub()
        .projects
        .with(|p| p.get(program_id).is_some_and(|s| s.blocker().is_none()))
}

/// Returns the reason why the project that contains `image` cannot accept an edit now. This read is
/// tracked.
///
/// Returns `None` if the project is loaded, idle, and has no error.
pub fn edit_blocker(program_id: &str) -> Option<String> {
    hub()
        .projects
        .with(|projects| match projects.get(program_id) {
            Some(state) => state.blocker(),
            None => Some(tr!("project-loading")),
        })
}

/// Returns the same result as [`ready`] without tracking. Listeners and tasks use it.
pub fn ready_untracked(program_id: &str) -> bool {
    let core = App::get();
    !core.cleanup.quitting.get_untracked()
        && core
            .hub
            .projects
            .with_untracked(|p| p.get(program_id).is_some_and(|s| s.blocker().is_none()))
}

/// Returns the knowledge of the project that contains `image` if the project can accept an edit.
pub fn document(program_id: &str) -> Option<Arc<Knowledge>> {
    ready_untracked(program_id)
        .then(|| snapshot(program_id))
        .flatten()
}

/// Marks the project that contains `image` as busy while an edit is being saved, or clears the
/// mark.
pub fn set_busy(program_id: &str, busy: bool) {
    hub().projects.update(|p| {
        if let Some(state) = p.get_mut(program_id) {
            state.status = if busy {
                ProjectStatus::Busy
            } else {
                ProjectStatus::Ready
            };
        }
    });
}

/// Starts an untitled project for a program imported from `source` into main window `window`.
///
/// Does nothing if the program already has a project.
pub fn ensure(program: Arc<Program>, source: Option<PathBuf>, window: WindowKey) {
    let hub = hub();
    if hub.projects.with_untracked(|p| p.contains_key(&program.id)) {
        return;
    }
    let program_id = program.id.clone();
    hub.projects.update(|p| {
        p.insert(Project {
            window,
            programs: vec![ProjectProgram::new(&program, source.clone())],
            document: None,
            status: ProjectStatus::Busy,
            file: None,
            saved: 0,
            name: program.name.clone(),
            source: source.clone(),
        });
    });
    tasks::run(async move {
        let result = zgui::reactive::blocking(move || {
            kirin_app::project::create(&program, source.as_deref())
        })
        .await;
        let mut closed = None;
        hub.projects.update(|p| {
            let Some(state) = p.get_mut(&program_id) else {
                // The project was closed while it was being created.
                closed = result.ok();
                return;
            };
            match result {
                Ok(document) => {
                    state.saved = document.revision();
                    state.document = Some(Arc::new(document));
                    state.status = ProjectStatus::Ready;
                }
                Err(error) => state.status = ProjectStatus::Failed(error),
            }
        });
        if let Some(document) = closed {
            crate::project::cleanup::discard(Arc::new(document));
        }
    });
}

/// Adopts a project opened from `file` into main window `window`.
///
/// `file` is `None` for an untitled project (e.g. the members of a static library imported into one
/// project). Each entry of `programs` contains an image and the path to its source.
pub fn install(
    programs: Vec<ProjectProgram>,
    name: String,
    document: Knowledge,
    file: Option<PathBuf>,
    window: WindowKey,
) {
    let Some(source) = programs.first().map(|program| program.source.clone()) else {
        crate::project::cleanup::discard(Arc::new(document));
        return;
    };
    let mut replaced = Vec::new();
    hub().projects.update(|p| {
        for program in &programs {
            if let Some(old) = p.get(&program.image).and_then(|s| s.document.clone()) {
                replaced.push(old);
            }
        }
        p.insert(Project {
            window,
            programs,
            saved: document.revision(),
            document: Some(Arc::new(document)),
            status: ProjectStatus::Ready,
            file,
            name,
            source,
        });
    });
    for old in replaced {
        crate::project::cleanup::discard(old);
    }
}

/// Adds programs to the project that contains image `project` and sets `document` as its knowledge.
///
/// The project has unsaved changes until the user saves it.
pub fn add_programs(project: &str, programs: Vec<ProjectProgram>, document: Knowledge) {
    let mut orphan = None;
    hub().projects.update(|p| {
        let Some(state) = p.get_mut(project) else {
            orphan = Some(document);
            return;
        };
        for program in programs {
            match state.program_mut(&program.image) {
                Some(recorded) => *recorded = program,
                None => state.programs.push(program),
            }
        }
        state.status = ProjectStatus::Ready;
        state.document = Some(Arc::new(document));
    });
    if let Some(document) = orphan {
        crate::project::cleanup::discard(Arc::new(document));
    }
}

/// Updates the display name of `image` in its project and installs `document` as its knowledge.
pub fn rename_program(program_id: &str, name: String, document: Knowledge) {
    let mut orphan = None;
    hub().projects.update(|p| {
        let Some(state) = p.get_mut(program_id) else {
            orphan = Some(document);
            return;
        };
        if let Some(program) = state.program_mut(program_id) {
            program.name = name;
        }
        state.status = ProjectStatus::Ready;
        state.document = Some(Arc::new(document));
    });
    if let Some(document) = orphan {
        crate::project::cleanup::discard(Arc::new(document));
    }
}

/// Removes `image` from the project containing `project` and installs `document` as its knowledge.
pub fn remove_program(project: &str, program_id: &str, document: Knowledge) {
    let mut orphan = None;
    hub().projects.update(|p| {
        let Some(state) = p.get_mut(project) else {
            orphan = Some(document);
            return;
        };
        state.programs.retain(|program| program.image != program_id);
        state.status = ProjectStatus::Ready;
        state.document = Some(Arc::new(document));
    });
    if let Some(document) = orphan {
        crate::project::cleanup::discard(Arc::new(document));
    } else {
        let released = vec![program_id.to_owned()];
        tasks::run(async move {
            zgui::reactive::blocking(move || kirin_app::decompile::release(&released)).await;
        });
    }
}

/// Forgets the project that contains `image`, stops its decompile servers, and deletes its working
/// copy.
///
/// The caller closes the views of the project.
pub fn close(program_id: &str) {
    let mut removed = None;
    hub().projects.update(|p| removed = p.remove(program_id));
    if let Some(state) = removed {
        let images = state.images();
        // Stopping servers waits for their processes.
        tasks::run(async move {
            zgui::reactive::blocking(move || kirin_app::decompile::release(&images)).await;
        });
        if let Some(document) = state.document {
            crate::project::cleanup::discard(document);
        }
    }
}

/// Result of an edit operation that installs the next knowledge and returns a value to the caller.
///
/// Work that also returns a value wraps the knowledge in an `Arc` so that the caller can keep
/// reading the knowledge that it installed.
pub trait Edited {
    /// Extra value returned by the edit alongside the updated knowledge.
    type Output;

    /// Splits the output into the next knowledge and a value for the caller.
    fn into_parts(self) -> (Arc<Knowledge>, Self::Output);
}

impl Edited for Knowledge {
    type Output = ();

    fn into_parts(self) -> (Arc<Knowledge>, ()) {
        (Arc::new(self), ())
    }
}

impl<T> Edited for (Arc<Knowledge>, T) {
    type Output = T;

    fn into_parts(self) -> (Arc<Knowledge>, T) {
        self
    }
}

/// Edits the knowledge of the project that contains `image` on a worker.
///
/// Marks the project busy while `work` runs and then installs the knowledge that it returns. The
/// edit finishes even if the caller stops awaiting it (e.g. when its window closes).
///
/// # Errors
///
/// Resolves to an error in these cases:
///
/// - `work` fails. The caller shows the error. Unlike [`change`], this does not mark the project
///   as failed.
/// - Kirin quits before the edit finishes.
pub fn edit<E, W>(
    program_id: &str,
    work: W,
) -> impl Future<Output = Result<E::Output, String>> + use<E, W>
where
    E: Edited + Send + 'static,
    E::Output: 'static,
    W: FnOnce() -> Result<E, String> + Send + 'static,
{
    let program_id = program_id.to_owned();
    set_busy(&program_id, true);
    let reply = tasks::run_with_reply(async move {
        let result = zgui::reactive::blocking(work).await.map(Edited::into_parts);
        let (document, output) = match result {
            Ok((document, output)) => (Some(document), Ok(output)),
            Err(error) => (None, Err(error)),
        };
        hub().projects.update(|p| {
            // A project closed during the edit drops its result.
            if let Some(state) = p.get_mut(&program_id) {
                state.status = ProjectStatus::Ready;
                if let Some(document) = document {
                    state.document = Some(document);
                }
            }
        });
        output
    });
    async move {
        // The reply is missing only if Kirin quit before the edit finished.
        reply
            .await
            .unwrap_or_else(|| Err(tr!("project-edit-lost-on-quit")))
    }
}

/// Returns an error unless the project that contains `image` can accept an edit made at `revision`.
///
/// A form checks this before saving so that an edit is never made against knowledge that the user
/// did not see.
///
/// # Errors
///
/// Returns an error that asks the user to reopen the form if the project changed since `revision`,
/// or if the project is busy or unavailable.
pub fn require_revision(program_id: &str, revision: u64) -> Result<(), String> {
    match document(program_id) {
        Some(document) if document.revision() == revision => Ok(()),
        Some(_) => Err(tr!("project-changed-reopen-form")),
        None => Err(tr!("project-busy-reopen-form")),
    }
}

/// Applies `operation` to the current knowledge of the image on a worker at its current revision.
///
/// An error from `operation` is stored as the failure of the project. Does nothing while the
/// project is not [`ready`].
pub fn change(
    program_id: &str,
    operation: impl FnOnce(&Knowledge, u64) -> Result<Knowledge, String> + Send + 'static,
) {
    let Some(document) = document(program_id) else {
        return;
    };
    let edit = edit(program_id, move || {
        operation(&document, document.revision())
    });
    let program_id = program_id.to_owned();
    tasks::run(async move {
        if let Err(error) = edit.await {
            hub().projects.update(|p| {
                if let Some(state) = p.get_mut(&program_id) {
                    state.status = ProjectStatus::Failed(error);
                }
            });
        }
    });
}

/// Undoes the last knowledge edit in the context's project.
pub fn undo(context: &ProgramContext) {
    change(&context.program.id, Knowledge::undo);
}

/// Redoes the last undone knowledge edit in the context's project.
pub fn redo(context: &ProgramContext) {
    change(&context.program.id, Knowledge::redo);
}

/// Returns the knowledge of the project that contains `image` once the project can accept an edit.
///
/// An imported project may still be initializing. Returns `None` if the project closed first.
pub(crate) async fn when_ready(program_id: &str) -> Option<Arc<Knowledge>> {
    let waited = program_id.to_owned();
    tasks::until(move || ready(&waited) || !hub().projects.with(|p| p.contains_key(&waited))).await;
    document(program_id)
}
