//! Importing binaries into a window.
//!
//! An import goes into the project of the window or into a new window. The user chooses which
//! when the window already contains a project. A recognized executable loads directly. A file
//! without an executable header, or any file imported as raw, goes through the raw-import wizard. A
//! static library goes through the member picker. Once the programs are open, Kirin opens the
//! Analysis options dialog for any programs not yet analyzed
//! (`crate::analysis::runs::after_import`). The wizards and dialogs are in `crate::forms`.

use std::path::PathBuf;

use crate::analysis::runs::{Choice, Target};
use crate::forms::import_target::Destination;
use crate::state::App;
use crate::state::commands::Invocation;
use crate::widgets::dialogs::PickFile;
use crate::widgets::dialogs::pick_file;
use crate::widgets::notifications::Tone;
use kirin_app::analysis::open::{self, Member, PreparedProgram};
use kirin_core::analysis::AnalysisOptions;
use kirin_core::raw_image::RawImage;
use zgui::prelude::*;

use crate::workspace::frame::{Banner, Workspace};

/// Imports `path` into the main window of `invocation` if that window is still open.
///
/// If `raw` is set, the raw-import wizard opens even for files with a recognized format.
pub fn begin_for(invocation: &Invocation, path: PathBuf, raw: bool) {
    if let Some(workspace) =
        crate::workspace::dock::workspaces::Workspaces::get().workspace_untracked(invocation.window)
    {
        begin(workspace, path, raw);
    }
}

/// Opens a file picker for a binary to import into `workspace`.
///
/// If `raw` is set, the raw-import wizard opens even for files with a recognized format.
pub fn choose(workspace: Workspace, raw: bool) {
    let title = if raw {
        tr!("import-raw-title")
    } else {
        tr!("workspace-import-dialog-title")
    };
    crate::workspace::dock::workspaces::Workspaces::get().spawn(workspace.key, async move {
        let chosen = pick_file(PickFile {
            title,
            ..PickFile::default()
        })
        .await;
        let _zone = zgui::reactive::enter_non_reactive_zone();
        if let Some(path) = chosen.into_iter().next() {
            begin(workspace, path, raw);
        }
    });
}

/// Opens a file picker for a binary and adds it directly to the project containing `project`.
pub fn choose_into(workspace: Workspace, project: String) {
    let title = tr!("workspace-import-dialog-title");
    crate::workspace::dock::workspaces::Workspaces::get().spawn(workspace.key, async move {
        let chosen = pick_file(PickFile {
            title,
            ..PickFile::default()
        })
        .await;
        let _zone = zgui::reactive::enter_non_reactive_zone();
        if let Some(path) = chosen.into_iter().next() {
            workspace.opening.into.set_value(Some(project));
            run(workspace, path, None);
        }
    });
}

/// Imports `path`, through the raw-import wizard if `raw` is set.
///
/// If the window contains a project, the user first chooses whether the import adds to it or opens
/// a new window.
pub fn begin(workspace: Workspace, path: PathBuf, raw: bool) {
    let start = move |workspace: Workspace, into: Option<String>, path: PathBuf| {
        workspace.opening.into.set_value(into);
        if raw {
            raw_wizard(workspace, path, false);
        } else {
            run(workspace, path, None);
        }
    };
    let Some(project) = workspace.project() else {
        start(workspace, None, path);
        return;
    };
    let title = App::get()
        .hub
        .projects
        .with_untracked(|p| p.get(&project).map(|state| state.title()))
        .unwrap_or_default();
    crate::forms::import_target::ask(
        workspace.frame.window_id(),
        kirin_app::text::file_name(&path),
        title,
        move |destination| match destination {
            Destination::Add => start(workspace, Some(project), path),
            Destination::NewWindow => {
                crate::workspace::session::startup::open_window_then(move |workspace| {
                    start(workspace, None, path)
                })
            }
        },
    );
}

/// Imports `path` in `workspace`.
///
/// If `raw` is given, the bytes are read with that interpretation. Without it, a file without an
/// executable header goes to the raw-import wizard, and a static library goes to the member picker.
pub fn run(workspace: Workspace, path: PathBuf, raw: Option<RawImage>) {
    workspace.dismiss_banner("open");
    let (request, generation) = workspace.opening.begin(kirin_app::text::file_name(&path));
    enum Imported {
        Program(Box<PreparedProgram>),
        /// The file has no executable header, so the user chooses how to read the bytes.
        Raw,
        /// Static library whose members the user chooses to import.
        Archive(Vec<Member>),
    }
    let retry = (path.clone(), raw.clone());
    let source = path.clone();
    crate::workspace::dock::workspaces::Workspaces::get().spawn(workspace.key, async move {
        let result = blocking(move || match raw {
            Some(mut raw) => {
                raw.source_identity = open::source_identity(&source)?;
                // Analysis follows once the view is open.
                let prepared = request
                    .load(open::Target::Raw {
                        file: &source,
                        raw: &raw,
                    })?
                    .prepare()?;
                Ok(Imported::Program(Box::new(prepared)))
            }
            None if open::needs_raw_import(&source)? => Ok(Imported::Raw),
            None if open::is_archive(&source) => Ok(Imported::Archive(request.members(&source)?)),
            None => Ok(Imported::Program(Box::new(
                request.load(open::Target::File(&source))?.prepare()?,
            ))),
        })
        .await;
        // The rest runs once outside reactive tracking and decides from a snapshot of the windows
        // and projects.
        let _zone = zgui::reactive::enter_non_reactive_zone();
        if !workspace.opening.finish(generation) {
            return;
        }
        match result {
            Ok(Imported::Program(prepared)) => finish(workspace, vec![*prepared]),
            Ok(Imported::Raw) => raw_wizard(workspace, path, true),
            Ok(Imported::Archive(members)) => archive_picker(workspace, path, members),
            Err(error) => {
                log::warn!(target: "kirin::ui", "Import of {} failed: {error}", retry.0.display());
                workspace.show_banner(Banner {
                    key: "open",
                    tone: Tone::Error,
                    title: Some(tr!(
                        "workspace-import-failed",
                        file = kirin_app::text::file_name(&retry.0),
                    )),
                    message: error,
                    retry: Some(retry),
                });
            }
        }
    });
}

/// Shows the raw-import wizard. `detected` is true if the file had no executable header.
fn raw_wizard(workspace: Workspace, path: PathBuf, detected: bool) {
    let again = path.clone();
    crate::forms::import_raw_binary::open(
        workspace.frame.window_id(),
        path,
        detected,
        move |raw| run(workspace, again.clone(), Some(raw)),
    );
}

/// Shows the static-library member picker and imports the chosen members into one project.
fn archive_picker(workspace: Workspace, path: PathBuf, members: Vec<Member>) {
    let archive = path.clone();
    crate::forms::import_archive::pick(
        workspace.frame.window_id(),
        path,
        members,
        move |selectors| import_members(workspace, archive.clone(), selectors),
    );
}

fn import_members(workspace: Workspace, path: PathBuf, selectors: Vec<String>) {
    let into = workspace
        .opening
        .into
        .try_get_value()
        .flatten()
        .filter(|project| workspace.project().as_ref() == Some(project));
    let adding = into.is_some();
    let (request, generation) = workspace.opening.begin(kirin_app::text::file_name(&path));
    let open = crate::project::files::open_images();
    let source = path.clone();
    crate::workspace::dock::workspaces::Workspaces::get().spawn(workspace.key, async move {
        let result = blocking(move || {
            crate::forms::import_archive::import_members(
                &request, &source, &selectors, &open, adding,
            )
        })
        .await;
        let _zone = zgui::reactive::enter_non_reactive_zone();
        if !workspace.opening.finish(generation) {
            // The import was replaced or cancelled, so the knowledge that it built is discarded.
            if let Ok(imported) = result
                && let Some(knowledge) = imported.knowledge
            {
                kirin_app::project::discard(&knowledge);
            }
            return;
        }
        match result {
            Ok(imported) => match imported.knowledge {
                None => match into {
                    Some(project) if !imported.programs.is_empty() => {
                        workspace.opening.into.set_value(None);
                        add_to_project(workspace, project, imported.programs);
                    }
                    _ => workspace
                        .frame
                        .toast(Tone::Info, tr!("members-already-open")),
                },
                Some(knowledge) => {
                    let stem = path
                        .file_stem()
                        .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
                    crate::project::knowledge::install(
                        crate::forms::import_archive::project_programs(&imported.programs),
                        stem,
                        knowledge,
                        None,
                        workspace.key,
                    );
                    show(workspace, imported.programs, None);
                }
            },
            Err(error) => workspace.show_banner(Banner {
                key: "open",
                tone: Tone::Error,
                title: Some(tr!(
                    "workspace-import-failed",
                    file = kirin_app::text::file_name(&path),
                )),
                message: error,
                retry: None,
            }),
        }
    });
}

/// Shows imported programs in the target project, or in a new untitled project.
///
/// A program that is already open is shown where it is.
pub fn finish(workspace: Workspace, prepared: Vec<PreparedProgram>) {
    let Some(first) = prepared.first() else {
        return;
    };
    let image = first.view.program.id.clone();
    let into = workspace
        .opening
        .into
        .try_update_value(Option::take)
        .flatten()
        .filter(|project| workspace.project().as_ref() == Some(project));
    if App::get()
        .hub
        .projects
        .with_untracked(|p| p.contains_key(&image))
    {
        crate::workspace::session::projects::show_open_project(
            workspace,
            &image,
            crate::workspace::session::projects::AlreadyOpen::File,
        );
        return;
    }
    match into {
        Some(project) => add_to_project(workspace, project, prepared),
        None => show(workspace, prepared, None),
    }
}

/// Opens views of the programs just imported and then opens the Analysis options for them.
fn show(workspace: Workspace, prepared: Vec<PreparedProgram>, project: Option<PathBuf>) {
    let targets: Vec<Target> = prepared.iter().map(Target::imported).collect();
    for prepared in prepared {
        crate::workspace::dock::views::open(workspace, prepared, project.clone());
    }
    crate::analysis::runs::after_import(targets, workspace.frame.handle());
}

/// Adds imported programs to `project` and shows them.
///
/// Shows a busy toast instead if the project is busy or has no document.
fn add_to_project(workspace: Workspace, project: String, prepared: Vec<PreparedProgram>) {
    let state = App::get().hub.projects.with_untracked(|p| {
        p.get(&project)
            .filter(|state| state.status != crate::state::hub::ProjectStatus::Busy)
            .map(|state| (state.document.clone(), state.file.clone()))
    });
    let Some((Some(document), file)) = state else {
        workspace
            .frame
            .toast(Tone::Info, tr!("workspace-project-busy-import"));
        return;
    };
    crate::project::knowledge::set_busy(&project, true);
    let programs = prepared
        .iter()
        .map(|prepared| {
            kirin_app::project::ProjectProgram::new(
                &prepared.view.program,
                Some(prepared.source.clone()),
            )
        })
        .collect();
    // The task runs to the end even if the window closes so that the project is never left busy.
    // The knowledge that the import builds is then installed or discarded.
    crate::state::tasks::run(async move {
        let (result, prepared) = blocking(move || {
            let result = crate::forms::import_target::add_programs(&document, &prepared);
            (result, prepared)
        })
        .await;
        let _zone = zgui::reactive::enter_non_reactive_zone();
        let result = match result {
            Ok(knowledge) => {
                crate::project::knowledge::add_programs(&project, programs, knowledge);
                Ok(())
            }
            Err(error) => {
                crate::project::knowledge::set_busy(&project, false);
                Err(error)
            }
        };
        let open = crate::workspace::dock::workspaces::Workspaces::get()
            .workspace_untracked(workspace.key)
            .is_some();
        // The window closed while the task ran. The programs remain in the project without a view.
        if !open {
            return;
        }
        match result {
            Ok(()) => show(workspace, prepared, file),
            Err(error) => workspace
                .frame
                .toast(Tone::Error, tr!("project-file-not-added", error = error)),
        }
    });
}

/// Runs analysis again with `options` for a program whose analysis cache is gone.
pub fn analyze_again(target: Target, options: AnalysisOptions) {
    crate::analysis::runs::start(
        vec![target],
        Choice {
            options,
            scan_folder: false,
        },
    );
}

/// Cancels the import running in `workspace`.
///
/// Without a running import, the analysis of the active program is cancelled.
pub fn cancel(workspace: Workspace) {
    if workspace.opening.cancel() {
        return;
    }
    if let Some(image) = workspace.active_image_untracked() {
        crate::analysis::runs::cancel(&image);
    }
}
