//! Tab details, unsaved-change marks, and the window title.
//!
//! A tab search entry shows a detail line under the name of the tab, and a tab shows a dot when its
//! project has unsaved changes. The window title shows the active project. This module also
//! contains the close command, which closes the focused panel.

use crate::state::App;
use kirin_app::navigation::PanelId;
use zgui::prelude::*;
use zgui::reactive::RenderEffect;

use crate::workspace::frame::{Frame, Workspace};

/// Returns the detail line shown under the name of a tab in the tab search, or `None` if there is
/// none.
///
/// For a program in a multi-file project, returns "in" followed by the title of the project. In a
/// single-file project, the line is the name of the program. The line appears only when that name
/// differs from the title of the project.
pub fn detail(id: PanelId) -> Option<String> {
    let app = App::get();
    let image = App::get().hub.image_of(id)?;
    let name = app
        .hub
        .contexts
        .with(|c| c.get(&id).map(|c| c.program.name.clone()))?;
    app.hub.projects.with(|projects| {
        let project = projects.get(&image)?;
        if project.programs.len() > 1 {
            Some(tr!("workspace-tab-in-project", project = project.title()))
        } else if project.title() != name {
            Some(name)
        } else {
            None
        }
    })
}

/// Returns `true` if the project of program view `id` has unsaved changes.
///
/// The tab of such a view shows a dot.
pub fn modified(id: PanelId) -> bool {
    let app = App::get();
    let Some(image) = App::get().hub.image_of(id) else {
        return false;
    };
    app.hub
        .projects
        .with(|projects| projects.get(&image).is_some_and(|p| p.modified()))
}

/// Returns the title for `workspace`'s main window (e.g. "libfoo › util.o • — Kirin").
///
/// The title shows the project of the active program. In a multi-file project, the title also shows
/// the program. Without an active program, the title is just "Kirin".
pub fn window_title(workspace: Workspace) -> String {
    let app = App::get();
    let Some(context) = workspace.active_context() else {
        return "Kirin".into();
    };
    app.hub
        .projects
        .with(|projects| {
            let project = projects.get(&context.program.image)?;
            let mut title = project.title();
            if project.programs.len() > 1 {
                title = format!("{title} › {}", context.program.name);
            }
            if project.modified() {
                title.push_str(" •");
            }
            Some(format!("{title} — Kirin"))
        })
        .unwrap_or_else(|| "Kirin".into())
}

/// Updates the window title whenever it changes, as long as the returned effect lives.
pub fn window_title_effect(workspace: Workspace) -> RenderEffect<()> {
    let last = StoredValue::new_local(String::new());
    RenderEffect::new(move |_| {
        let title = window_title(workspace);
        if last.with_value(|l| *l != title) {
            if let Some(handle) = workspace.frame.handle() {
                handle.set_title(title.clone());
            }
            last.set_value(title);
        }
    })
}

/// Closes the focused panel, matching its close button.
///
/// If no panel in the window has focus, closes the active program view of the window.
pub fn close(frame: Frame, workspace: Workspace) {
    let panel = frame
        .dock
        .focused()
        .filter(|p| frame.dock.contains(*p))
        .or_else(|| {
            workspace
                .active_view_untracked()
                .filter(|p| frame.dock.contains(*p))
        });
    if let Some(panel) = panel {
        crate::workspace::session::projects::close_panel(panel);
    }
}
