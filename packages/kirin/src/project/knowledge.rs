//! Opens projects and edits their knowledge.
//!
//! Projects are kept in `app.hub.projects`, where any image of a project finds it. Each edit runs
//! on a worker against the current revision of the knowledge, and the project is marked busy until
//! it finishes. The result replaces the project's knowledge, and every view, panel and menu that
//! reads it updates.
//!
//! Functions here read without tracking unless their documentation says otherwise, so they are safe
//! in listeners. Tracked code should read `app.hub.projects` or
//! [`crate::state::hub::Hub::knowledge`].

use std::collections::BTreeMap;
use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;

use crate::state::hub::{Project, WindowKey};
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

/// Returns the knowledge of the project holding `image`.
pub fn snapshot(image: &str) -> Option<Arc<Knowledge>> {
    hub()
        .projects
        .with_untracked(|p| p.get(image).and_then(|s| s.document.clone()))
}

/// Returns true if the project holding `image` can accept an edit now. This read is tracked.
///
/// A project accepts edits once its knowledge has loaded, as long as nothing is being saved into
/// it, it has no error, and Kirin is not quitting.
pub fn ready(image: &str) -> bool {
    if crate::project::cleanup::quitting() {
        return false;
    }
    hub().projects.with(|p| {
        p.get(image)
            .is_some_and(|s| s.document.is_some() && !s.busy && s.error.is_none())
    })
}

/// Explains why the project holding `image` cannot accept an edit now. This read is tracked.
///
/// Returns `None` when the project is loaded, idle and has no error.
pub fn edit_blocker(image: &str) -> Option<String> {
    hub().projects.with(|projects| {
        let Some(state) = projects.get(image) else {
            return Some("Annotations are loading".into());
        };
        if let Some(error) = &state.error {
            Some(error.clone())
        } else if state.busy {
            Some("Project storage is busy".into())
        } else if state.document.is_none() {
            Some("Annotations are unavailable".into())
        } else {
            None
        }
    })
}

/// Returns the same answer as [`ready`] without tracking, for listeners and tasks.
pub fn ready_now(image: &str) -> bool {
    let core = App::get();
    !core.cleanup.quitting.get_untracked()
        && core.hub.projects.with_untracked(|p| {
            p.get(image)
                .is_some_and(|s| s.document.is_some() && !s.busy && s.error.is_none())
        })
}

/// Returns the knowledge of the project holding `image` if the project can accept an edit.
pub fn document(image: &str) -> Option<Arc<Knowledge>> {
    ready_now(image).then(|| snapshot(image)).flatten()
}

/// Marks the project holding `image` as busy while an edit is being saved, or clears the mark.
pub fn set_busy(image: &str, busy: bool) {
    hub().projects.update(|p| {
        if let Some(state) = p.get_mut(image) {
            state.busy = busy;
        }
    });
}

/// Starts an untitled project for a program imported from `source` into main window `window`.
///
/// Does nothing if the program already has a project.
pub fn ensure(program: Arc<Program>, source: Option<PathBuf>, window: WindowKey) {
    let hub = hub();
    if hub
        .projects
        .with_untracked(|p| p.contains_key(&program.image))
    {
        return;
    }
    let image = program.image.clone();
    hub.projects.update(|p| {
        p.insert(
            image.clone(),
            Project {
                window,
                names: BTreeMap::from([(image.clone(), program.name.clone())]),
                analyses: program
                    .analysis
                    .iter()
                    .map(|options| (image.clone(), options.clone()))
                    .collect(),
                manual: Default::default(),
                images: vec![image.clone()],
                sources: source
                    .iter()
                    .map(|path| (image.clone(), path.clone()))
                    .collect(),
                busy: true,
                name: program.name.clone(),
                source: source.clone(),
                ..Project::default()
            },
        );
    });
    tasks::run(async move {
        let result = zgui::reactive::blocking(move || {
            kirin_app::project::create(&program, source.as_deref())
        })
        .await;
        let mut closed = None;
        hub.projects.update(|p| {
            let Some(state) = p.get_mut(&image) else {
                // Closed while it was created.
                closed = result.ok();
                return;
            };
            state.busy = false;
            match result {
                Ok(document) => {
                    state.saved = document.revision();
                    state.document = Some(Arc::new(document));
                }
                Err(error) => state.error = Some(error),
            }
        });
        if let Some(document) = closed {
            crate::project::cleanup::discard(Arc::new(document));
        }
    });
}

/// Adopts a project opened from `file` as the project of main window `window`.
///
/// `file` is `None` for an untitled project, such as the members of a static library imported
/// into one project. `programs` lists its images, each with the path its source is read from.
pub fn install(
    programs: Vec<ProjectProgram>,
    name: String,
    document: Knowledge,
    file: Option<PathBuf>,
    window: WindowKey,
) {
    let Some((image, source)) = programs
        .first()
        .map(|program| (program.image.clone(), program.source.clone()))
    else {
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
        p.insert(
            image,
            Project {
                window,
                images: programs.iter().map(|p| p.image.clone()).collect(),
                sources: programs
                    .iter()
                    .map(|p| (p.image.clone(), p.source.clone()))
                    .collect(),
                members: programs
                    .iter()
                    .filter_map(|p| Some((p.image.clone(), p.member.clone()?)))
                    .collect(),
                names: programs
                    .iter()
                    .map(|p| (p.image.clone(), p.name.clone()))
                    .collect(),
                analyses: programs
                    .iter()
                    .filter_map(|p| Some((p.image.clone(), p.analysis.clone()?)))
                    .collect(),
                manual: programs
                    .iter()
                    .filter(|p| p.manual)
                    .map(|p| p.image.clone())
                    .collect(),
                saved: document.revision(),
                document: Some(Arc::new(document)),
                file,
                name,
                source: Some(source),
                ..Project::default()
            },
        );
    });
    for old in replaced {
        crate::project::cleanup::discard(old);
    }
}

/// Adds programs to the open project holding `project`, with `document` describing them.
///
/// The project stays unsaved until the user saves it.
pub fn add_programs(project: &str, programs: Vec<ProjectProgram>, document: Knowledge) {
    let mut orphan = None;
    hub().projects.update(|p| {
        let Some(state) = p.get_mut(project) else {
            orphan = Some(document);
            return;
        };
        for program in programs {
            if !state.images.contains(&program.image) {
                state.images.push(program.image.clone());
            }
            state
                .sources
                .insert(program.image.clone(), program.source.clone());
            state
                .names
                .insert(program.image.clone(), program.name.clone());
            if let Some(options) = program.analysis {
                state.analyses.insert(program.image.clone(), options);
            }
            if program.manual {
                state.manual.insert(program.image.clone());
            }
            if let Some(member) = program.member {
                state.members.insert(program.image, member);
            }
        }
        state.busy = false;
        state.document = Some(Arc::new(document));
    });
    if let Some(document) = orphan {
        crate::project::cleanup::discard(Arc::new(document));
    }
}

/// Forgets the project holding `image`, stops its decompile servers and deletes its working copy.
///
/// The caller closes its views.
pub fn close(image: &str) {
    let mut removed = None;
    hub().projects.update(|p| removed = p.remove(image));
    if let Some(state) = removed {
        let images = state.images.clone();
        // Stopping servers waits for their processes.
        tasks::run(async move {
            zgui::reactive::blocking(move || kirin_app::decompile::release(&images)).await;
        });
        if let Some(document) = state.document {
            crate::project::cleanup::discard(document);
        }
    }
}

/// Output of the work of an edit: the next knowledge, with anything the caller wants back.
///
/// Work that returns more than the knowledge shares it in an `Arc`, so the caller can keep
/// reading the knowledge it installed.
pub trait Edited {
    /// Value the edit resolves to besides the knowledge it installs.
    type Output;

    /// Splits the output into the next knowledge and the value for the caller.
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

/// Edits the knowledge of the project holding `image` on a worker.
///
/// Marks the project busy while `work` runs, then installs the knowledge it returns. The edit and
/// its bookkeeping finish even if the caller stops awaiting, such as when its window closes.
///
/// # Errors
///
/// Resolves to the error of `work`, for the caller to show. The error is not shown elsewhere.
pub fn edit<E, W>(
    image: &str,
    work: W,
) -> impl Future<Output = Result<E::Output, String>> + use<E, W>
where
    E: Edited + Send + 'static,
    E::Output: 'static,
    W: FnOnce() -> Result<E, String> + Send + 'static,
{
    let image = image.to_owned();
    set_busy(&image, true);
    let reply = tasks::run_with_reply(async move {
        let result = zgui::reactive::blocking(work).await.map(Edited::into_parts);
        let (document, output) = match result {
            Ok((document, output)) => (Some(document), Ok(output)),
            Err(error) => (None, Err(error)),
        };
        hub().projects.update(|p| {
            // A project closed during the edit drops its result.
            if let Some(state) = p.get_mut(&image) {
                state.busy = false;
                if let Some(document) = document {
                    state.document = Some(document);
                    state.error = None;
                }
            }
        });
        output
    });
    async move {
        // There is no reply only when Kirin quit before the edit finished.
        reply
            .await
            .unwrap_or_else(|| Err("Kirin quit before the edit was saved.".into()))
    }
}

/// Returns an error unless the project holding `image` can take an edit made at `revision`.
///
/// A form checks this before saving, so an edit is never made against knowledge the user did not
/// see.
///
/// # Errors
///
/// Returns why the form must be reopened: the project is busy, unavailable or changed.
pub fn require_revision(image: &str, revision: u64) -> Result<(), String> {
    match document(image) {
        Some(document) if document.revision() == revision => Ok(()),
        Some(_) => Err("The project changed; reopen this form.".into()),
        None => Err("The project is busy or unavailable; reopen this form.".into()),
    }
}

/// Applies `operation` to the current knowledge of the image on a worker.
///
/// The edit is made at the current revision. Its error is kept as the project error, where
/// knowledge errors appear. Does nothing while the project is not [`ready`].
pub fn change(
    image: &str,
    operation: impl FnOnce(&Knowledge, u64) -> Result<Knowledge, String> + Send + 'static,
) {
    let Some(document) = document(image) else {
        return;
    };
    let edit = edit(image, move || operation(&document, document.revision()));
    let image = image.to_owned();
    tasks::run(async move {
        if let Err(error) = edit.await {
            hub().projects.update(|p| {
                if let Some(state) = p.get_mut(&image) {
                    state.error = Some(error);
                }
            });
        }
    });
}

/// Undoes the last knowledge edit of the project holding the context's program.
pub fn undo(context: &ProgramContext) {
    change(&context.program.image, Knowledge::undo);
}

/// Redoes the last undone knowledge edit of the project holding the context's program.
pub fn redo(context: &ProgramContext) {
    change(&context.program.image, Knowledge::redo);
}

/// Runs `operation` on the knowledge of the project holding `image` once it can take an edit.
///
/// Polls until then, because the project of an import may still be being created. Returns `None`
/// if the project closed first.
pub(crate) async fn when_ready(image: &str) -> Option<Arc<Knowledge>> {
    loop {
        let exists = hub().projects.with_untracked(|p| p.contains_key(image));
        if !exists {
            return None;
        }
        if let Some(document) = document(image) {
            return Some(document);
        }
        tasks::sleep(std::time::Duration::from_millis(200)).await;
    }
}
