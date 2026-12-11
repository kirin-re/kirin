//! Tab details and tab commands.
//!
//! This covers the line under a tab's name in the tab search, the unsaved-changes dot, the window
//! title, and the commands that switch to the next or previous tab, jump to a tab by position or
//! close one.

use crate::state::App;
use kirin_app::navigation::PanelId;
use zgui::prelude::*;
use zgui::reactive::RenderEffect;

use crate::workspace::frame::{Frame, Workspace};

/// Returns the image that program view `id` shows.
fn image_of(app: App, id: PanelId) -> Option<String> {
    app.hub
        .contexts
        .with(|c| c.get(&id).map(|c| c.program.image.clone()))
}

/// Returns the line shown under a tab's name in the tab search.
///
/// For a file in a multi-file project, this is the project's name. For a single-file project, it is
/// the file name, if that differs from the project's name.
pub fn detail(id: PanelId) -> Option<String> {
    let app = App::get();
    let image = image_of(app, id)?;
    let name = app
        .hub
        .contexts
        .with(|c| c.get(&id).map(|c| c.program.name.clone()))?;
    app.hub.projects.with(|projects| {
        let project = projects.get(&image)?;
        if project.programs.len() > 1 {
            Some(format!("in {}", project.title()))
        } else if project.title() != name {
            Some(name)
        } else {
            None
        }
    })
}

/// Returns true if the project of a program view has unsaved changes, in which case its tab shows a
/// dot.
pub fn modified(id: PanelId) -> bool {
    let app = App::get();
    let Some(image) = image_of(app, id) else {
        return false;
    };
    app.hub
        .projects
        .with(|projects| projects.get(&image).is_some_and(|p| p.modified()))
}

/// Returns the title of the main window of `workspace`, such as "libfoo › util.o • — Kirin".
///
/// The title names the project of the active program. In a multi-file project, tabs only show the
/// file name, so the title is where the project appears. Without a program, the title is just
/// "Kirin".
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

/// Keeps the window's title naming its active project, for as long as the effect lives.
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

/// Selects the next or previous tab of the focused group, in bar order.
pub fn step(frame: Frame, forward: bool) {
    frame.dock.next_tab(forward);
}

/// Selects tab `n` (1 to 8) of the focused group.
///
/// Tab 9 selects the last tab.
pub fn select(frame: Frame, n: usize) {
    frame.dock.tab(n);
}

/// Closes the focused panel, like its close button does.
///
/// If no panel has focus, it closes the active program view's tab.
pub fn close(frame: Frame, workspace: Workspace) {
    let panel = frame
        .dock
        .focused()
        .filter(|p| frame.dock.contains(*p))
        .or_else(|| workspace.active_view().filter(|p| frame.dock.contains(*p)));
    if let Some(panel) = panel {
        crate::workspace::projects::close_panel(panel);
    }
}
