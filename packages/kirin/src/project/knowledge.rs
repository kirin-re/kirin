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
use kirin_app::knowledge::{Knowledge, Property};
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

/// Ends an edit of the project of `image`, clearing busy and installing the knowledge of `result`.
///
/// When `report_error` is true, an error is shown where knowledge errors appear. The error is
/// returned either way, for a form to show.
pub fn finish(
    image: &str,
    result: Result<Knowledge, String>,
    report_error: bool,
) -> Option<String> {
    let error = result.as_ref().err().cloned();
    hub().projects.update(|p| {
        let state = p.get_or_default(image);
        state.busy = false;
        match result {
            Ok(document) => {
                state.document = Some(Arc::new(document));
                state.error = None;
            }
            Err(error) => state.error = report_error.then_some(error),
        }
    });
    error
}

/// Applies `operation` to the current knowledge of the image on a worker.
///
/// The edit is made at the current revision, and errors appear where knowledge errors do. Does
/// nothing while the project is not [`ready`].
pub fn change(
    image: &str,
    operation: impl FnOnce(&Knowledge, u64) -> Result<Knowledge, String> + Send + 'static,
) {
    let Some(document) = document(image) else {
        return;
    };
    let image = image.to_owned();
    set_busy(&image, true);
    tasks::run(async move {
        let result =
            zgui::reactive::blocking(move || operation(&document, document.revision())).await;
        finish(&image, result, true);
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

/// Commits an edit from a form.
///
/// Marks the project busy, runs `work` on a worker and installs the result.
/// The work and its bookkeeping finish even if the caller stops awaiting because its window
/// closed.
///
/// # Errors
///
/// Resolves to the error of the edit, for the form to show. The error is not shown elsewhere.
pub fn commit<W>(image: &str, work: W) -> impl Future<Output = Result<(), String>> + use<W>
where
    W: FnOnce() -> Result<Knowledge, String> + Send + 'static,
{
    let image = image.to_owned();
    set_busy(&image, true);
    let reply = tasks::run_with_reply(async move {
        let result = zgui::reactive::blocking(work).await;
        finish(&image, result, false)
    });
    async move {
        match reply.await {
            Some(Some(error)) => Err(error),
            _ => Ok(()),
        }
    }
}

/// Saves a name or comment typed in the annotation editor for the address of the context.
///
/// `opened` is the knowledge that the form was opened with. A project that changed meanwhile is
/// refused, so an edit is never made against knowledge the user did not see. Clearing the value
/// removes the annotation.
pub fn save_annotation(
    context: &ProgramContext,
    opened: Arc<Knowledge>,
    property: Property,
    value: String,
) -> impl Future<Output = Result<(), String>> + 'static {
    let image = context.program.image.clone();
    let refused = if !ready_now(&image) {
        Some("Project is busy or unavailable; reload annotations and reopen this form.")
    } else if snapshot(&image).is_none_or(|current| current.revision() != opened.revision()) {
        Some("Project changed; reopen the form before saving.")
    } else {
        None
    };
    let program = context.program.clone();
    let location = program.location(context.address());
    let work = refused.is_none().then(|| {
        commit(&image, move || {
            opened.edit(opened.revision(), &program, location, property, value)
        })
    });
    async move {
        match (refused, work) {
            (Some(reason), _) => Err(reason.to_owned()),
            (None, Some(work)) => work.await,
            (None, None) => Ok(()),
        }
    }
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
