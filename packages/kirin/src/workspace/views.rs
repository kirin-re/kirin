//! Opens program views for the programs that an import or a project brought in.
//!
//! A program view's model lives in its panel. This module decides where the view goes and records
//! the project in the recent files.

use std::path::PathBuf;

use crate::state::App;
use kirin_app::analysis::open::PreparedProgram;
use kirin_app::navigation::PanelId;
use zgui::prelude::*;

use crate::workspace::frame::Workspace;
use crate::workspace::workspaces::Workspaces;

/// Shows a prepared program in a new program view of `workspace`, and focuses it.
///
/// The view takes the place of the welcome panel when the window shows no program yet. `project`
/// is the file the program was opened from.
pub fn open(workspace: Workspace, prepared: PreparedProgram, project: Option<PathBuf>) -> PanelId {
    // Untitled imports are listed once they are saved.
    if let Some(file) = &project {
        Workspaces::get().recent.remember(
            file,
            prepared.view.program.raw_image.as_ref(),
            Some(prepared.source.as_path()),
        );
    }
    let first = !workspace.has_views();
    let id = create(prepared);
    // Added first, so that the view takes the welcome panel's tab group before the panel goes.
    crate::workspace::shell::add_panel(workspace.key, id);
    if first {
        crate::workspace::layout::remove_welcome(workspace);
    }
    id
}

fn create(prepared: PreparedProgram) -> PanelId {
    let id = kirin_app::identity::allocate();
    crate::panels::program::create(
        App::get(),
        id,
        prepared.view,
        prepared.notes,
        Some(prepared.source),
    );
    id
}

/// Moves program view `id` to `address`.
pub fn navigate(id: PanelId, address: u64) {
    crate::panels::program::navigate(App::get(), id, address);
}

/// Shows program `image` of the project.
///
/// Its view is shown in whichever window holds it. Otherwise the program opens again in
/// `workspace`.
pub fn show_program(workspace: Workspace, image: &str) {
    let app = App::get();
    let shown = app.hub.contexts.with_untracked(|c| {
        c.iter()
            .find(|(_, context)| context.program.image == image)
            .map(|(id, _)| *id)
    });
    if let Some(view) = shown {
        crate::workspace::shell::show_panel(view);
        return;
    }
    let found = app.hub.projects.with_untracked(|projects| {
        let project = projects.get(image)?;
        Some((
            kirin_app::project::ProjectProgram {
                image: image.to_owned(),
                name: project.names.get(image).cloned().unwrap_or_default(),
                source: project.sources.get(image)?.clone(),
                raw: None,
                member: project.members.get(image).cloned(),
                analysis: project.analyses.get(image).cloned(),
                manual: project.manual.contains(image),
            },
            project.file.clone(),
        ))
    });
    let Some((program, file)) = found else {
        return;
    };
    spawn_local(async move {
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
                    crate::workspace::import::analyze_again(target, options);
                }
            }
            Err(error) => workspace
                .frame
                .toast(crate::widgets::alerts::Tone::Error, error),
        }
    });
}

/// Shows the built-in sample program (`--sample`) in a program view of `workspace`.
pub fn open_sample(workspace: Workspace) {
    let view = match kirin_app::program_view::ProgramView::new(kirin_core::program::sample()) {
        Ok(view) => view,
        Err(error) => {
            log::warn!(target: "kirin::ui", "The sample program could not be shown: {error}");
            return;
        }
    };
    let id = kirin_app::identity::allocate();
    crate::panels::program::create(App::get(), id, view, Vec::new(), None);
    crate::workspace::shell::add_panel(workspace.key, id);
    crate::workspace::layout::remove_welcome(workspace);
}
