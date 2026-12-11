//! Adds, shows and closes panels in main windows, and handles hub events in the window they
//! concern.

use crate::state::App;
use crate::state::hub::{Reveal, ViewsClosed, WindowKey};
use crate::state::panels::PanelKind;
use kirin_app::navigation::PanelId;
use zdock::{Dock, Place};
use zgui::prelude::*;

use crate::workspace::panel_kinds::{PROGRAM, WELCOME};
use crate::workspace::workspaces::Workspaces;

/// Returns the panels of `kind` in main window `window`, including its detached windows.
///
/// The main window's panels come first, the most recently active first, and then those of the
/// detached windows. Show decompiler picks the first decompiler in this order.
pub fn panels_of(window: WindowKey, kind: PanelKind) -> Vec<PanelId> {
    let app = App::get();
    let workspaces = Workspaces::get();
    // Tracked through each dock's layout and the panel store's membership.
    let _ = app.panels.of_kind(kind);
    let of_kind = |dock: Dock| {
        dock.panels()
            .into_iter()
            .filter(|id| app.panels.kind(*id) == Some(kind))
            .collect::<Vec<_>>()
    };
    let mut found = Vec::new();
    if let Some(workspace) = workspaces.workspace(window) {
        let dock = workspace.dock();
        let mut main = of_kind(dock);
        let recent = dock.recent();
        main.sort_by_key(|id| recent.iter().position(|p| p == id).unwrap_or(usize::MAX));
        found.extend(main);
    }
    for detached in workspaces.detached_of(window) {
        found.extend(of_kind(detached.frame.dock));
    }
    found
}

/// Returns the zgui window that main window `window` stands for, while it is open.
pub fn handle(window: WindowKey) -> Option<WindowHandle> {
    Workspaces::get()
        .workspace_untracked(window)
        .and_then(|w| w.frame.handle())
}

/// Returns the zgui window of the main window that was focused last.
pub fn focused_handle() -> Option<WindowHandle> {
    handle(Workspaces::get().focused.get_untracked()?)
}

/// Runs command `id` in the main window that was focused last, if it targets the application.
///
/// Dialog windows have no workspace, so their keys for application commands run through the last
/// focused main window and follow the same rules as any other command. Returns false, without
/// running it, for a command that does not target the application.
pub fn run_app_command(id: &str) -> bool {
    let application = App::get()
        .commands
        .command(id)
        .is_some_and(|command| command.target == kirin_app::commands::Target::Application);
    if application && let Some(workspace) = Workspaces::get().frontmost() {
        crate::workspace::dispatch::run(workspace.frame, id);
    }
    application
}

/// Provides the dock mounts and starts handling hub events.
pub fn install(app: App) {
    crate::workspace::dock_host::provide_mounts();
    app.hub.reveal.listen(reveal);
    app.hub.views_closed.listen(|event: &ViewsClosed| {
        crate::workspace::projects::views_closed(event.window);
    });
}

/// Adds panel `id`, whose model already exists, to main window `window` and shows it.
///
/// The panel goes where [`place_for`] says. The panel's kind is told where it was placed.
pub fn add_panel(window: WindowKey, id: PanelId) {
    let Some(workspace) = Workspaces::get().workspace_untracked(window) else {
        return;
    };
    let dock = workspace.dock();
    dock.add(id, place_for(dock, id));
    placed(id, window);
    dock.activate(id);
}

/// Returns where panel `id` goes when it is added to `dock`.
///
/// It joins the tab group of the most recently active panel of its kind, or of the first one in
/// layout order if none has been active. A new program view therefore goes among the program views.
/// A panel whose kind has no panel there joins the focused group.
pub fn place_for(dock: Dock, id: PanelId) -> Place {
    let app = App::get();
    let family = |panel: PanelId| match app.panels.kind(panel) {
        // The welcome panel holds the place of the program views until the first one opens.
        Some(WELCOME) => Some(PROGRAM),
        kind => kind,
    };
    let own = family(id);
    dock.recent()
        .into_iter()
        .chain(dock.panels())
        .find(|p| *p != id && family(*p) == own && dock.contains(*p))
        .map_or(Place::Focused, Place::Group)
}

/// Tells panel `id`'s kind that it is now in main window `window`.
pub fn placed(id: PanelId, window: WindowKey) {
    let app = App::get();
    // A program view restored from the session opened its project before it had a window.
    if app.panels.kind(id) == Some(crate::workspace::panel_kinds::PROGRAM)
        && app
            .hub
            .projects
            .with_untracked(|p| p.values().any(|s| s.window == 0))
    {
        app.hub.projects.update(|projects| {
            let images: Vec<String> = projects
                .iter()
                .filter(|(_, s)| s.window == 0)
                .map(|(image, _)| image.clone())
                .collect();
            for image in images {
                if let Some(state) = projects.get_mut(&image) {
                    state.window = window;
                }
            }
        });
    }
    if let Some(placed) = app.panels.spec_of(id).and_then(|spec| spec.placed) {
        placed(id, window);
    }
}

/// Shows panel `id` wherever it is: its tab and its window.
pub fn show_panel(id: PanelId) {
    let Some(frame) = Workspaces::get().frame_of(id) else {
        return;
    };
    frame.dock.activate(id);
    if let Some(handle) = frame.handle() {
        handle.focus();
    }
}

/// Shows the address a companion asks for, in the window holding its program view.
///
/// The view's window is not raised: the companion may sit in a detached window, which keeps the
/// focus so that its list can still be used.
fn reveal(event: &Reveal) {
    if let Some(frame) = Workspaces::get().frame_of(event.source) {
        frame.dock.activate(event.source);
    }
    crate::workspace::views::navigate(event.source, event.address);
}
