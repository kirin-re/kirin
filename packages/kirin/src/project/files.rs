//! Opening, saving, and closing project files.
//!
//! The functions here also report on open projects for unsaved-changes prompts and the recent files
//! list.
//!
//! Each project is identified by its image, and each main window has at most one project. Edits go
//! to a private working copy at once, and only Save writes the project file. File work runs on
//! workers and returns futures that resolve on the UI thread.
//!
//! Functions read state without tracking unless their docs say otherwise, so they are safe to call
//! from listeners.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::state::App;
use crate::state::hub::WindowKey;
use crate::widgets::notifications::Tone;
use kirin_app::analysis::open::{OpenRequest, PreparedProgram};
use kirin_app::knowledge::Knowledge;
use kirin_app::navigation::PanelId;
use kirin_app::project::{self, Orphan};
use kirin_core::analysis::AnalysisOptions;
use zgui::prelude::*;

/// Source that [`open`] reads. It is a project file, or a working copy that a stopped Kirin left
/// behind.
#[derive(Clone, Debug)]
pub enum Load {
    File(PathBuf),
    Recovered(Orphan),
}

impl Load {
    /// Returns the project file, or `None` if there is none.
    pub fn file(&self) -> Option<PathBuf> {
        match self {
            Load::File(file) => Some(file.clone()),
            Load::Recovered(orphan) => orphan.file.clone(),
        }
    }

    /// Returns the file that [`open`] reads, which is the working copy for a recovered project.
    pub fn path(&self) -> PathBuf {
        match self {
            Load::File(file) => file.clone(),
            Load::Recovered(orphan) => orphan.working.clone(),
        }
    }

    /// Returns the name shown while the project opens and in "Could not open {label}".
    pub fn label(&self) -> String {
        match self {
            Load::File(file) => file
                .file_name()
                .unwrap_or(file.as_os_str())
                .to_string_lossy()
                .into_owned(),
            Load::Recovered(orphan) => orphan.name.clone(),
        }
    }

    /// Returns the project name. It is the file stem, or the name of a recovered untitled project.
    pub fn name(&self) -> String {
        match (self.file(), self) {
            (Some(file), _) => file
                .file_stem()
                .map_or_else(String::new, |s| s.to_string_lossy().into_owned()),
            (None, Load::Recovered(orphan)) => orphan.name.clone(),
            (None, Load::File(_)) => String::new(),
        }
    }
}

/// Program of a project that was just opened.
///
/// Its view opens at once. `pending` is the analysis still to run in the background, if any.
pub struct OpenedProgram {
    pub prepared: PreparedProgram,
    /// Analysis to run in the background once the view is open.
    ///
    /// Start it with [`crate::analysis::runs::start`] and pass `Choice { options, scan_folder:
    /// false }` and `Target::imported(&prepared)`.
    pub pending: Option<AnalysisOptions>,
}

/// Outcome of opening a project.
pub enum Opening {
    /// The project was opened into a working copy. Call [`adopt`] to attach it to the window.
    Opened(Box<OpenedProject>),
    /// A project that contains this image is already open. The caller shows it instead of opening a
    /// second copy.
    AlreadyOpen(String),
}

/// Project opened on a worker that is not yet adopted.
pub struct OpenedProject {
    opened: project::Opened,
    programs: Vec<OpenedProgram>,
}

impl OpenedProject {
    /// Discards the opened project without adopting it, because a newer open request replaced this
    /// one.
    pub fn discard(self) {
        crate::project::cleanup::discard(Arc::new(self.opened.knowledge));
        for program in self.programs {
            crate::state::retire::retire(crate::state::retire::parts(program.prepared.view));
        }
    }
}

/// Returns the image that identifies each open project.
pub fn open_images() -> Vec<String> {
    App::get()
        .hub
        .projects
        .with_untracked(|p| p.keys().cloned().collect())
}

/// Returns the image of an already-open project that shares an image with `file`, if any.
///
/// A caller can show that project instead of opening `file` a second time.
pub async fn already_open(file: PathBuf) -> Option<String> {
    let open = open_images();
    zgui::reactive::blocking(move || {
        project::programs_of(&file).ok().and_then(|images| {
            images
                .into_iter()
                .find(|program_id| open.contains(program_id))
        })
    })
    .await
}

/// Opens `load` on a worker, starting with its working copy and then each program.
///
/// A program comes from the analysis cache when the cache matches how the project was analyzed.
/// Otherwise, it is loaded. Starting another open in the same window cancels `request`, so the
/// caller checks a generation before it adopts the result.
pub async fn open(load: Load, request: OpenRequest) -> Result<Opening, String> {
    let open = open_images();
    zgui::reactive::blocking(move || {
        if let Ok(images) = project::programs_of(&load.path())
            && let Some(program_id) = images
                .into_iter()
                .find(|program_id| open.contains(program_id))
        {
            return Ok(Opening::AlreadyOpen(program_id));
        }
        let opened = match &load {
            Load::File(file) => project::open(file)?,
            Load::Recovered(orphan) => project::recover(orphan)?,
        };
        let programs = opened
            .programs
            .iter()
            .map(|program| {
                let (loaded, pending) = request.load_program(program)?;
                Ok(OpenedProgram {
                    prepared: loaded.prepare()?,
                    pending,
                })
            })
            .collect::<Result<Vec<_>, String>>();
        match programs {
            Ok(programs) => Ok(Opening::Opened(Box::new(OpenedProject {
                opened,
                programs,
            }))),
            Err(error) => {
                project::discard(&opened.knowledge);
                Err(error)
            }
        }
    })
    .await
}

/// Installs a project returned by [`open`] into main window `window`.
///
/// Returns its programs so that the workspace can open their views and start their pending
/// analyses. A recovered project keeps its changes unsaved, and an untitled project remains
/// untitled.
pub fn adopt(load: &Load, opened: OpenedProject, window: WindowKey) -> Vec<OpenedProgram> {
    let OpenedProject { opened, programs } = opened;
    let program_id = opened.programs.first().map(|p| p.image.clone());
    crate::project::knowledge::install(
        opened.programs,
        load.name(),
        opened.knowledge,
        load.file(),
        window,
    );
    // Recovered changes are not in the file yet.
    if let (Load::Recovered(orphan), Some(program_id)) = (load, program_id) {
        App::get().hub.projects.update(|p| {
            if let Some(state) = p.get_mut(&program_id) {
                state.saved = orphan.saved;
            }
        });
    }
    programs
}

/// Returns the working copies with changes to recover that no running Kirin holds. Results are
/// sorted newest first.
///
/// This process keeps each returned copy locked until it is recovered or discarded.
pub async fn orphans() -> Vec<Orphan> {
    zgui::reactive::blocking(project::orphans).await
}

/// Deletes a working copy that the user chose not to recover.
pub async fn discard_orphan(working: PathBuf) {
    zgui::reactive::blocking(move || project::discard_orphan(&working)).await;
}

/// Project that was just saved, with its entry for the recent files list.
#[derive(Clone, Debug)]
pub struct Saved {
    pub image: String,
    pub file: PathBuf,
    /// Title of the recent entry, which is the file stem.
    ///
    /// The detail line is the path, or the interpretation and path of a raw image.
    pub title: String,
    pub detail: String,
}

/// Saves the project that contains `image`.
///
/// Opens a file picker if the project has no file or if `choose` is true, as for Save As. Problems
/// are reported as toasts in `here`. The caller then lists the project among the recent files and
/// saves the session.
///
/// # Returns
///
/// Returns `None` if nothing was saved, in these cases:
///
/// - The project was still being prepared.
/// - The file picker was cancelled.
/// - The write failed.
pub async fn save(program_id: String, choose: bool, here: Option<WindowId>) -> Option<Saved> {
    let core = App::get();
    let state = core.hub.projects.with_untracked(|p| {
        p.get(&program_id).map(|state| {
            (
                state.document.clone(),
                state.file.clone(),
                state.source.clone(),
                state.title(),
            )
        })
    });
    let Some((Some(document), file, source, title)) = state else {
        core.notifications
            .show(here, Tone::Info, tr!("project-busy"));
        return None;
    };
    let file = match file.clone().filter(|_| !choose) {
        Some(file) => file,
        None => {
            let directory = file
                .as_ref()
                .or(source.as_ref())
                .and_then(|path| path.parent())
                .map(PathBuf::from)
                .or_else(dirs::home_dir)
                .unwrap_or_else(|| PathBuf::from("."));
            let chosen = crate::widgets::dialogs::save_file(crate::widgets::dialogs::SaveFile {
                title: tr!("project-save-dialog-title"),
                directory: Some(directory),
                name: Some(format!("{title}.{}", project::EXTENSION)),
                filter: Some((tr!("project-file-filter"), vec![project::EXTENSION.into()])),
            })
            .await?;
            project::with_extension(&chosen)
        }
    };
    write(program_id, document, file, here).await
}

/// Saves the project containing `image` to `file` (or its current file when `None`) without
/// opening a file picker dialog.
pub async fn save_to_path(
    program_id: String,
    file: Option<PathBuf>,
) -> Result<(Saved, u64), String> {
    let core = App::get();
    let state = core.hub.projects.with_untracked(|p| {
        p.get(&program_id)
            .map(|state| (state.document.clone(), state.file.clone()))
    });
    let Some((Some(document), existing_file)) = state else {
        return Err("Project is not open or is still being prepared.".into());
    };
    let target = match file {
        Some(path) => project::with_extension(&path),
        None => existing_file.ok_or_else(|| {
            "Project has not been saved yet; pass `path` (a .kirin file path) to save it."
                .to_owned()
        })?,
    };
    let revision = document.revision();
    let write_target = target.clone();
    let doc = document.clone();
    zgui::reactive::blocking(move || project::save(&doc, &write_target)).await?;
    let mut source = None;
    core.hub.projects.update(|p| {
        if let Some(state) = p.get_mut(&program_id) {
            state.file = Some(target.clone());
            state.saved = revision;
            source = Some(state.source.clone());
        }
    });
    log::info!(target: "kirin::ui", "Saved project {}", target.display());
    let (title, detail) = recent_label(&program_id, &target, source.flatten().as_deref());
    Ok((
        Saved {
            image: program_id,
            file: target,
            title,
            detail,
        },
        revision,
    ))
}

/// Writes the project and records it as saved.
///
/// The write runs as a separate task. It completes even if the caller stops waiting (e.g. when the
/// prompt that asked for it closes) so that a written file never looks unsaved.
async fn write(
    program_id: String,
    document: Arc<Knowledge>,
    file: PathBuf,
    here: Option<WindowId>,
) -> Option<Saved> {
    crate::state::tasks::run_with_reply(write_now(program_id, document, file, here))
        .await
        .flatten()
}

async fn write_now(
    program_id: String,
    document: Arc<Knowledge>,
    file: PathBuf,
    here: Option<WindowId>,
) -> Option<Saved> {
    let core = App::get();
    let revision = document.revision();
    let target = file.clone();
    let result = zgui::reactive::blocking(move || project::save(&document, &target)).await;
    if let Err(error) = result {
        core.notifications.show(here, Tone::Error, error);
        return None;
    }
    let mut source = None;
    core.hub.projects.update(|p| {
        if let Some(state) = p.get_mut(&program_id) {
            state.file = Some(file.clone());
            state.saved = revision;
            source = Some(state.source.clone());
        }
    });
    log::info!(target: "kirin::ui", "Saved project {}", file.display());
    let (title, detail) = recent_label(&program_id, &file, source.flatten().as_deref());
    Some(Saved {
        image: program_id,
        file,
        title,
        detail,
    })
}

/// Returns the title and detail line for a saved project in the recent files list.
///
/// The title is the file name without its extension.
///
/// For a raw image, the detail line puts the interpretation before the path, as in
/// "ARM:LE:32:v7:default · Thumb at 0x8000000, /path". The interpretation comes first so that a
/// long path is truncated before it.
pub fn recent_label(program_id: &str, file: &Path, source: Option<&Path>) -> (String, String) {
    let program = App::get().hub.contexts.with_untracked(|c| {
        c.values()
            .find(|context| context.program.id == program_id)
            .map(|context| context.program.clone())
    });
    let title = file
        .file_stem()
        .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
    let detail = match program.as_ref().and_then(|p| p.raw_image.as_ref()) {
        Some(raw) => crate::workspace::session::recent::raw_label(raw, source.unwrap_or(file)),
        None => file.display().to_string(),
    };
    (title, detail)
}

/// Returns whether the project that contains `image` has unsaved changes and its title.
pub fn modified(program_id: &str) -> Option<(bool, String)> {
    App::get().hub.projects.with_untracked(|p| {
        p.get(program_id)
            .map(|state| (state.modified(), state.title()))
    })
}

/// Returns the image and title of each project with unsaved changes. Quitting shows a prompt for
/// each of them.
pub fn modified_projects() -> Vec<(String, String)> {
    App::get().hub.projects.with_untracked(|p| {
        p.iter()
            .filter(|(_, state)| state.modified())
            .map(|(program_id, state)| (program_id.clone(), state.title()))
            .collect()
    })
}

/// Returns the image of each untitled project in `window`.
///
/// Untitled projects have no file, so a later session could not reopen them. Quitting closes these
/// projects.
pub fn untitled_of(window: WindowKey) -> Vec<String> {
    App::get().hub.projects.with_untracked(|p| {
        p.iter()
            .filter(|(_, state)| state.file.is_none() && state.window == window)
            .map(|(program_id, _)| program_id.clone())
            .collect()
    })
}

/// Returns the program views that show any program in the project that contains `image`.
pub fn views_of(program_id: &str) -> Vec<PanelId> {
    let hub = App::get().hub;
    let images = hub.projects.with_untracked(|p| {
        p.get(program_id)
            .map_or_else(|| vec![program_id.to_owned()], |project| project.images())
    });
    hub.contexts.with_untracked(|c| {
        c.iter()
            .filter(|(_, context)| images.contains(&context.program.id))
            .map(|(id, _)| *id)
            .collect()
    })
}

/// Returns `true` if the project that contains `image` still has an open view, or if no project
/// contains it.
///
/// Call this after a close has settled. A layout reset replaces views in a single update, and
/// checking earlier would count the replaced views as closed.
///
/// When this returns `false`, the project has lost its last view. The workspace then either asks
/// about unsaved changes or calls [`close`](crate::project::knowledge::close).
pub fn still_open(program_id: &str) -> bool {
    let hub = App::get().hub;
    let images = hub
        .projects
        .with_untracked(|p| p.get(program_id).map(|project| project.images()));
    let Some(images) = images else {
        return true;
    };
    hub.contexts.with_untracked(|c| {
        c.values()
            .any(|context| images.contains(&context.program.id))
    })
}

/// Returns the project image and title if closing `panel` needs an unsaved-changes prompt.
///
/// That is the case when `panel` is the last view of a project with unsaved changes.
pub fn last_view_of_modified(panel: PanelId) -> Option<(String, String)> {
    let hub = App::get().hub;
    let program_id = hub.image_of_untracked(panel)?;
    let (images, modified, title) = hub.projects.with_untracked(|p| {
        p.get(&program_id)
            .map(|project| (project.images(), project.modified(), project.title()))
    })?;
    let others = hub.contexts.with_untracked(|c| {
        c.iter()
            .any(|(other, context)| *other != panel && images.contains(&context.program.id))
    });
    (!others && modified).then_some((program_id, title))
}

/// Finishes quitting once every modified project has been saved or discarded.
///
/// Deletes every working copy, waits for the deletions to finish, and then calls `exit`. Saved
/// projects remain listed so that their files are still part of the saved session. Does nothing if
/// a quit has already begun.
pub fn finish_quit(exit: impl FnOnce() + 'static) {
    if !crate::project::cleanup::begin_quit() {
        return;
    }
    let documents: Vec<_> = App::get().hub.projects.with_untracked(|p| {
        p.values()
            .filter_map(|state| state.document.clone())
            .collect()
    });
    for document in documents {
        crate::project::cleanup::discard(document);
    }
    let shutdown = crate::analysis::decode::shutdown();
    crate::state::tasks::run(async move {
        shutdown.await;
        crate::project::cleanup::quit_when_idle(exit);
    });
}
