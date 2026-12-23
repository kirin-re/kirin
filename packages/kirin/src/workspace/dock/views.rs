//! Opening program views for the programs that an import or a project brings in.
//!
//! The model of a program view is stored with its panel in the panel store. This module chooses
//! where the view goes and adds the project to the recent files.

use std::path::PathBuf;

use crate::state::App;
use kirin_app::analysis::open::PreparedProgram;
use kirin_app::navigation::PanelId;
use zgui::prelude::*;

use crate::workspace::dock::workspaces::Workspaces;
use crate::workspace::frame::Workspace;

/// Shows a prepared program in a new program view of `workspace` and focuses it.
///
/// The view takes the place of the welcome panel when the window shows no program yet. `project` is
/// the project file the program was opened from, if any.
pub fn open(workspace: Workspace, prepared: PreparedProgram, project: Option<PathBuf>) -> PanelId {
    // Untitled imports are not listed until they are saved to a file.
    if let Some(file) = &project {
        Workspaces::get().recent.remember(
            file,
            prepared.view.program.raw_image.as_ref(),
            Some(prepared.source.as_path()),
        );
    }
    let first = !workspace.has_views();
    let id = create(prepared);
    if first {
        crate::workspace::dock::layout::enter_project_mode(workspace, id);
    } else {
        crate::workspace::dock::shell::add_panel(workspace.key, id);
    }
    id
}

fn create(prepared: PreparedProgram) -> PanelId {
    if prepared.from_cache {
        crate::analysis::decode::mark_cached(&prepared.view.program.image);
    }
    let id = kirin_app::identity::allocate();
    crate::panels::program::create(id, prepared.view, prepared.notes, Some(prepared.source));
    id
}

/// Shows the view of program `image` in the window that contains it.
///
/// If no view of the program is open, the program is loaded again in `workspace`.
pub fn show_program(workspace: Workspace, image: &str) {
    let app = App::get();
    let shown = app.hub.contexts.with_untracked(|c| {
        c.iter()
            .find(|(_, context)| context.program.image == image)
            .map(|(id, _)| *id)
    });
    if let Some(view) = shown {
        crate::workspace::dock::shell::show_panel(view);
        return;
    }
    let found = app.hub.projects.with_untracked(|projects| {
        let project = projects.get(image)?;
        Some((project.program(image)?.clone(), project.file.clone()))
    });
    let Some((program, file)) = found else {
        return;
    };
    Workspaces::get().spawn(workspace.key, async move {
        let request = kirin_app::analysis::open::OpenRequest::default();
        let result = blocking(move || {
            let (opened, pending) = request.load_program(&program)?;
            Ok::<_, String>((opened.prepare()?, pending))
        })
        .await;
        let _zone = zgui::reactive::enter_non_reactive_zone();
        match result {
            Ok((prepared, pending)) => {
                let target = crate::analysis::runs::Target::imported(&prepared);
                open(workspace, prepared, file);
                if let Some(options) = pending {
                    crate::workspace::session::import::analyze_again(target, options);
                }
            }
            Err(error) => workspace
                .frame
                .toast(crate::widgets::notifications::Tone::Error, error),
        }
    });
}
