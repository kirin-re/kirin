//! Adds, shows and closes panels in main windows, and handles hub events in the window they
//! concern.

use crate::state::App;
use crate::state::hub::{Reveal, ViewsClosed, WindowKey};
use crate::state::panels::PanelKind;
use kirin_app::navigation::PanelId;
use kirin_dock::{Place, Side};
use zgui::prelude::*;

use crate::workspace::workspaces::Workspaces;

/// Area of a main window that a new panel is added to.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Placement {
    /// Among the program views.
    Center,
    Left,
    Right,
    Bottom,
}

/// Returns the panels of `kind` in main window `window`, including its detached windows.
///
/// The order is the right sidebar, the center, the left sidebar, the bottom dock and then the
/// detached windows. Show decompiler picks the first decompiler in this order.
pub fn panels_of(window: WindowKey, kind: PanelKind) -> Vec<PanelId> {
    let app = App::get();
    let workspaces = Workspaces::get();
    // Tracked through each dock's layout and the panel store's membership.
    let _ = app.panels.of_kind(kind);
    let of_kind = |dock: kirin_dock::Dock| {
        dock.panels()
            .into_iter()
            .filter(|id| app.panels.kind(*id) == Some(kind))
            .collect::<Vec<_>>()
    };
    let mut found = Vec::new();
    if let Some(workspace) = workspaces.workspace(window) {
        let dock = workspace.dock();
        let mut main = of_kind(dock);
        main.sort_by_key(|id| match dock.region_of(*id) {
            Some(kirin_dock::Region::Side(Side::Right)) => 0,
            Some(kirin_dock::Region::Center) => 1,
            Some(kirin_dock::Region::Side(Side::Left)) => 2,
            _ => 3,
        });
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

/// Runs application-wide command `id` in the main window that was focused last.
///
/// Dialog windows have no workspace, so their application-wide keys, listed in
/// [`crate::state::commands::APPLICATION`], run through the last focused main window and follow the
/// same rules as any other command.
pub fn run_app_command(id: &str) {
    if let Some(workspace) = Workspaces::get().frontmost() {
        crate::workspace::dispatch::run(workspace.frame, id);
    }
}

/// Provides the dock mounts and starts handling hub events.
pub fn install(app: App) {
    crate::workspace::dock_host::provide_mounts();
    app.hub.reveal.listen(reveal);
    app.hub.views_closed.listen(|event: &ViewsClosed| {
        crate::workspace::projects::views_closed(event.window);
    });
}

/// Adds panel `id`, whose model already exists, to main window `window` and shows it. The panel's
/// kind is told where it was placed.
pub fn add_panel(window: WindowKey, id: PanelId, placement: Placement) {
    let Some(workspace) = Workspaces::get().workspace_untracked(window) else {
        return;
    };
    let dock = workspace.dock();
    let place = match placement {
        Placement::Center => Place::Center,
        Placement::Left => Place::Side(Side::Left),
        Placement::Right => Place::Side(Side::Right),
        Placement::Bottom => Place::Side(Side::Bottom),
    };
    dock.add(id, place);
    if let Place::Side(side) = place {
        dock.set_side_open(side, true);
    }
    placed(id, window);
    dock.activate(id);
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

/// Shows panel `id` wherever it is: its tab, its side dock, its window.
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
