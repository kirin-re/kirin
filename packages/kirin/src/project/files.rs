//! Opens, saves and closes project files, and answers questions about open projects for the
//! unsaved-changes prompts and the recent files list.
//!
//! Any image in a project identifies it, and each main window holds at most one project. Edits are
//! written to a private working copy straight away, and only Save writes the project file. File
//! work runs on workers and returns futures that resolve on the UI thread.
//!
//! Unless a function says otherwise, it reads state without tracking, so it is safe to call from
//! listeners.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::state::App;
use crate::state::hub::WindowKey;
use crate::widgets::alerts::Tone;
use kirin_app::analysis::open::{OpenRequest, PreparedProgram};
use kirin_app::knowledge::Knowledge;
use kirin_app::navigation::PanelId;
use kirin_app::project::{self, Orphan};
use kirin_core::analysis::AnalysisOptions;
use zgui::prelude::*;

/// Source that [`open`] reads: a project file, or a working copy that a stopped Kirin left.
#[derive(Clone, Debug)]
pub enum Load {
    File(PathBuf),
    Recovered(Orphan),
}

impl Load {
    /// Returns the project file, if there is one.
    pub fn file(&self) -> Option<PathBuf> {
        match self {
            Load::File(file) => Some(file.clone()),
            Load::Recovered(orphan) => orphan.file.clone(),
        }
    }

    /// Returns the file to read.
    pub fn path(&self) -> PathBuf {
        match self {
            Load::File(file) => file.clone(),
            Load::Recovered(orphan) => orphan.working.clone(),
        }
    }

    /// Returns the name shown while it opens and in "Could not open {label}".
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

    /// Returns the project name: the file stem, or the name of a recovered untitled project.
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
/// Holds the view that opens at once, and the analysis still to run when the cache no longer holds
/// it.
pub struct OpenedProgram {
    pub prepared: PreparedProgram,
    /// Analysis to run in the background once the view is open.
    ///
    /// Start it with [`crate::analysis::runs::start`], passing `Choice { options, scan_folder:
    /// false }` and `Target::imported(&prepared)`.
    pub pending: Option<AnalysisOptions>,
}

/// Outcome of opening a project.
pub enum Opening {
    /// The project was opened into a working copy. Call [`adopt`] to make it the window's project.
    Opened(Box<OpenedProject>),
    /// A project holding this image is already open. The caller shows it instead of opening a
    /// second copy.
    AlreadyOpen(String),
}

/// A project opened on a worker, not yet adopted.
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

/// Returns the images of all open programs.
pub fn open_images() -> Vec<String> {
    App::get()
        .hub
        .projects
        .with_untracked(|p| p.keys().cloned().collect())
}

/// Returns the open project that holds one of the images `file` describes, if any.
///
/// Open project shows such a project instead of opening it twice.
pub async fn already_open(file: PathBuf) -> Option<String> {
    let open = open_images();
    zgui::reactive::blocking(move || {
        project::images_of(&file)
            .ok()
            .and_then(|images| images.into_iter().find(|image| open.contains(image)))
    })
    .await
}

/// Opens `load` on a worker: its working copy, then each program.
///
/// A program comes from the analysis cache when the cache matches how the project analyzed it,
/// and is only loaded otherwise. `request` cancels the open: a newer open in the same window
/// cancels the older open, so check a generation before adopting the result.
pub async fn open(load: Load, request: OpenRequest) -> Result<Opening, String> {
    let open = open_images();
    zgui::reactive::blocking(move || {
        if let Ok(images) = project::images_of(&load.path())
            && let Some(image) = images.into_iter().find(|image| open.contains(image))
        {
            return Ok(Opening::AlreadyOpen(image));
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

/// Installs a project that [`open`] returned as the project of main window `window`.
///
/// Returns its programs, for the workspace to open views of them and start their pending
/// analyses. The changes of a recovered project stay unsaved, and an untitled project stays
/// untitled.
pub fn adopt(load: &Load, opened: OpenedProject, window: WindowKey) -> Vec<OpenedProgram> {
    let OpenedProject { opened, programs } = opened;
    let image = opened.programs.first().map(|p| p.image.clone());
    crate::project::knowledge::install(
        opened.programs,
        load.name(),
        opened.knowledge,
        load.file(),
        window,
    );
    // Recovered changes are not in the file yet.
    if let (Load::Recovered(orphan), Some(image)) = (load, image) {
        App::get().hub.projects.update(|p| {
            if let Some(state) = p.get_mut(&image) {
                state.saved = orphan.saved;
            }
        });
    }
    programs
}

/// Returns working copies with changes to recover that no running Kirin holds, newest first.
///
/// Each copy stays locked by this process until it is recovered or discarded.
pub async fn orphans() -> Vec<Orphan> {
    zgui::reactive::blocking(project::orphans).await
}

/// Deletes a working copy the user chose not to recover.
pub async fn discard_orphan(working: PathBuf) {
    zgui::reactive::blocking(move || project::discard_orphan(&working)).await;
}

/// Returns the first image of the project in `window`.
///
/// This read is tracked, unlike the other functions here.
pub fn of_window(window: WindowKey) -> Option<String> {
    App::get()
        .hub
        .projects
        .with(|p| p.of_window(window).map(|(image, _)| image.clone()))
}

/// A project that was saved: where, and what the recent files list says about it.
#[derive(Clone, Debug)]
pub struct Saved {
    pub image: String,
    pub file: PathBuf,
    /// Title of the recent entry: the file stem.
    ///
    /// The detail line holds the path, or the interpretation and path of a raw image.
    pub title: String,
    pub detail: String,
}

/// Saves the project holding `image`.
///
/// Asks for a file when the project has none or `choose` is true (Save As). Problems show as
/// toasts in `here`. The workspace then lists the project among the recent files and saves the
/// session.
///
/// # Returns
///
/// Returns `None` if nothing was saved: the project was still being prepared, the file picker was
/// cancelled, or the write failed.
pub async fn save(image: String, choose: bool, here: Option<WindowId>) -> Option<Saved> {
    let core = App::get();
    let state = core.hub.projects.with_untracked(|p| {
        p.get(&image).map(|state| {
            (
                state.document.clone(),
                state.file.clone(),
                state.source.clone(),
                state.title(),
            )
        })
    });
    let Some((Some(document), file, source, title)) = state else {
        core.toasts.show(
            here,
            Tone::Info,
            "The project is still being prepared. Try again in a moment.",
        );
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
                title: "Save project".into(),
                directory: Some(directory),
                name: Some(format!("{title}.{}", project::EXTENSION)),
                filter: Some(("Kirin projects".into(), vec![project::EXTENSION.into()])),
            })
            .await?;
            project::with_extension(&chosen)
        }
    };
    write(image, document, file, here).await
}

/// Writes the project and records it as saved.
///
/// Runs to completion even when the caller stops awaiting, such as when the prompt that asked
/// closes, so a written file never looks unsaved.
async fn write(
    image: String,
    document: Arc<Knowledge>,
    file: PathBuf,
    here: Option<WindowId>,
) -> Option<Saved> {
    crate::state::tasks::run_with_reply(write_now(image, document, file, here))
        .await
        .flatten()
}

async fn write_now(
    image: String,
    document: Arc<Knowledge>,
    file: PathBuf,
    here: Option<WindowId>,
) -> Option<Saved> {
    let core = App::get();
    let revision = document.revision();
    let target = file.clone();
    let result = zgui::reactive::blocking(move || project::save(&document, &target)).await;
    if let Err(error) = result {
        core.toasts.show(here, Tone::Error, error);
        return None;
    }
    let mut source = None;
    core.hub.projects.update(|p| {
        if let Some(state) = p.get_mut(&image) {
            state.file = Some(file.clone());
            state.saved = revision;
            source = Some(state.source.clone());
        }
    });
    log::info!(target: "kirin::ui", "Saved project {}", file.display());
    let (title, detail) = recent_label(&image, &file, source.flatten().as_deref());
    Some(Saved {
        image,
        file,
        title,
        detail,
    })
}

/// Returns the title and detail line for a saved project in the recent files list.
///
/// The title is the file name without its extension. For a raw image, the detail line puts the
/// interpretation before the path, as in "Generic ARM/Thumb v7 little endian · Thumb at 0x8000000,
/// /path", so that a long path is truncated before the interpretation is.
pub fn recent_label(image: &str, file: &Path, source: Option<&Path>) -> (String, String) {
    let program = App::get().hub.contexts.with_untracked(|c| {
        c.values()
            .find(|context| context.program.image == image)
            .map(|context| context.program.clone())
    });
    let title = file
        .file_stem()
        .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
    let detail = match program.as_ref().and_then(|p| p.raw_image.as_ref()) {
        Some(raw) => raw_label(raw, source.unwrap_or(file)),
        None => file.display().to_string(),
    };
    (title, detail)
}

/// Returns the interpretation and path of a raw image, for recent entries.
pub fn raw_label(raw: &kirin_core::raw_image::RawImage, source: &Path) -> String {
    let processor = kirin_core::raw_image::target_index(&raw.target)
        .map(|i| kirin_core::raw_image::TARGETS[i].0)
        .map_or(raw.target.as_str(), |label| {
            label.split_once(" — ").map_or(label, |(name, _)| name)
        });
    // ARM and Thumb share a processor entry; keep them apart.
    let mode = match raw.isa.as_deref() {
        Some("thumb") => " · Thumb",
        Some("arm") => " · ARM",
        _ => "",
    };
    // Where its lowest region is loaded, which is usually the image's base.
    let at = raw.regions.iter().map(|r| r.address).min().unwrap_or(0);
    format!("{processor}{mode} at 0x{at:x}, {}", source.display())
}

/// Returns the title of the project holding `image` and whether it has unsaved changes.
pub fn modified(image: &str) -> Option<(bool, String)> {
    App::get()
        .hub
        .projects
        .with_untracked(|p| p.get(image).map(|state| (state.modified(), state.title())))
}

/// Returns the first image and the title of every project with unsaved changes. Quit asks about
/// each of them.
pub fn modified_projects() -> Vec<(String, String)> {
    App::get().hub.projects.with_untracked(|p| {
        p.iter()
            .filter(|(_, state)| state.modified())
            .map(|(image, state)| (image.clone(), state.title()))
            .collect()
    })
}

/// Returns the first image of each untitled project in `window`.
///
/// Quitting closes these projects, because the next session could not reopen them.
pub fn untitled_of(window: WindowKey) -> Vec<String> {
    App::get().hub.projects.with_untracked(|p| {
        p.iter()
            .filter(|(_, state)| state.file.is_none() && state.window == window)
            .map(|(image, _)| image.clone())
            .collect()
    })
}

/// Returns the program views that show any program in the project holding `image`.
pub fn views_of(image: &str) -> Vec<PanelId> {
    let hub = App::get().hub;
    let images = hub.projects.with_untracked(|p| {
        p.get(image)
            .map_or_else(|| vec![image.to_owned()], |project| project.images.clone())
    });
    hub.contexts.with_untracked(|c| {
        c.iter()
            .filter(|(_, context)| images.contains(&context.program.image))
            .map(|(id, _)| *id)
            .collect()
    })
}

/// Returns true if the project holding `image` still has an open view, or if no project holds it.
///
/// Call it after a close has settled. A layout reset replaces views in a single update, and
/// checking earlier would count the replaced views as closed. When this returns false, the project
/// has lost its last view, and the workspace either asks about unsaved changes or calls [`close`].
pub fn still_open(image: &str) -> bool {
    let hub = App::get().hub;
    let images = hub
        .projects
        .with_untracked(|p| p.get(image).map(|project| project.images.clone()));
    let Some(images) = images else {
        return true;
    };
    hub.contexts.with_untracked(|c| {
        c.values()
            .any(|context| images.contains(&context.program.image))
    })
}

/// Returns the image and title of the project that `panel` shows, if closing `panel` must ask about
/// unsaved changes first.
///
/// That is the case when `panel` is the last view of its project and the project has unsaved
/// changes.
pub fn last_view_of_modified(panel: PanelId) -> Option<(String, String)> {
    let hub = App::get().hub;
    let image = hub
        .contexts
        .with_untracked(|c| c.get(&panel).map(|context| context.program.image.clone()))?;
    let (images, modified, title) = hub.projects.with_untracked(|p| {
        p.get(&image)
            .map(|project| (project.images.clone(), project.modified(), project.title()))
    })?;
    let others = hub.contexts.with_untracked(|c| {
        c.iter()
            .any(|(other, context)| *other != panel && images.contains(&context.program.image))
    });
    (!others && modified).then_some((image, title))
}

/// Forgets the project holding `image` and deletes its working copy, without asking.
///
/// The workspace closes its views afterwards, so that their closing does not ask again.
pub fn close(image: &str) {
    crate::project::knowledge::close(image);
}

/// Finishes quitting once every modified project was saved or discarded.
///
/// Deletes every working copy, waits for that to finish, then calls `exit`. Saved projects stay
/// listed, so the session still records their files. Does nothing if a quit has already begun.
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

/// Joins project names into a phrase such as "a", "a and b" or "a, b and 2 others".
pub fn names(list: &[String]) -> String {
    match list {
        [] => String::new(),
        [one] => one.clone(),
        [a, b] => format!("{a} and {b}"),
        [a, b, rest @ ..] => format!("{a}, {b} and {} others", rest.len()),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn unsaved_project_names_read_as_a_sentence() {
        let list = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        assert_eq!(super::names(&list(&["a"])), "a");
        assert_eq!(super::names(&list(&["a", "b"])), "a and b");
        assert_eq!(
            super::names(&list(&["a", "b", "c", "d"])),
            "a, b and 2 others"
        );
    }
}
