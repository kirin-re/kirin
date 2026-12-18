//! Adding, placing, and showing panels in main windows, and handling hub events.

use crate::state::App;
use crate::state::hub::{Reveal, ViewsClosed, WindowKey};
use crate::state::panels::{PanelKind, Placement};
use kirin_app::navigation::PanelId;
use zdock::{Dock, Place};
use zgui::prelude::*;

use crate::workspace::dock::panel_kinds::{PROGRAM, WELCOME};
use crate::workspace::dock::workspaces::Workspaces;
use crate::workspace::frame::Frame;

/// Returns the panels of `kind` in main window `window`, including its detached windows.
///
/// The panels of the main window come first, most recently active first. The panels of its detached
/// windows follow. Show decompiler picks the first decompiler in this order.
pub fn panels_of(window: WindowKey, kind: PanelKind) -> Vec<PanelId> {
    let app = App::get();
    let workspaces = Workspaces::get();
    // Reading the panels of `kind` from the store makes reactive callers update when a panel of
    // that kind is added or removed.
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

/// Returns the zgui handle of main window `window`, or `None` if the window is not open.
pub fn handle(window: WindowKey) -> Option<WindowHandle> {
    Workspaces::get()
        .workspace_untracked(window)
        .and_then(|w| w.frame.handle())
}

/// Runs application command `id` in the main window that was focused last.
///
/// Dialog windows have no workspace of their own, so their application commands run in the last
/// focused main window, just like any other command.
///
/// # Returns
///
/// Returns `true` if `id` targets the application. The command does not run when no main window
/// exists.
///
/// Returns `false` if `id` targets something else. In that case, nothing runs.
pub fn run_app_command(id: &str) -> bool {
    let application = App::get()
        .commands
        .command(id)
        .is_some_and(|command| command.target == kirin_app::commands::Target::Application);
    if application && let Some(workspace) = Workspaces::get().frontmost() {
        crate::workspace::commands::dispatch::run(workspace.frame, id);
    }
    application
}

/// Provides the dock mounts and starts handling hub events.
pub fn install() {
    let app = App::get();
    crate::workspace::dock::dock_host::provide_mounts();
    app.hub.reveal.listen(reveal);
    app.hub.views_closed.listen(|event: &ViewsClosed| {
        crate::workspace::session::projects::views_closed(event.window);
    });
}

/// Adds panel `id`, whose model already exists, to main window `window` and shows it.
///
/// The panel goes where [`place_for`] chooses. The `placed` hook of its kind then runs.
fn allowed_in_workspace(workspace: crate::workspace::frame::Workspace, id: PanelId) -> bool {
    let app = App::get();
    if app.panels.kind(id) == Some(PROGRAM) {
        return true;
    }
    !crate::workspace::dock::layout::requires_open_project(id) || workspace.has_views()
}

pub fn add_panel(window: WindowKey, id: PanelId) {
    let Some(workspace) = Workspaces::get().workspace_untracked(window) else {
        return;
    };
    if !allowed_in_workspace(workspace, id) {
        crate::workspace::session::projects::forget(id);
        return;
    }
    let dock = workspace.dock();
    dock.add(id, place_for(dock, id));
    placed(id, window);
    dock.activate(id);
}

/// Adds panel `id`, whose model already exists, into `target`'s tab group in `frame` and shows it.
pub fn add_panel_in(frame: Frame, id: PanelId, target: PanelId) {
    if let Some(workspace) = Workspaces::get().workspace_untracked(frame.main)
        && !allowed_in_workspace(workspace, id)
    {
        crate::workspace::session::projects::forget(id);
        return;
    }
    frame.dock.add(id, Place::Group(target));
    placed(id, frame.main);
    frame.dock.activate(id);
}

/// Shows the first panel of `kind` in main window `window`.
///
/// If the window has no such panel, `create` creates the model of a new one, which opens where the
/// [`Placement`] of `kind` puts it. Returns the panel that is shown.
pub fn show_or_open(
    window: WindowKey,
    kind: PanelKind,
    create: impl FnOnce() -> PanelId,
) -> PanelId {
    let found = panels_of(window, kind).into_iter().next();
    let id = match found {
        Some(id) => id,
        None => {
            let id = create();
            let spec = App::get()
                .panels
                .spec(kind)
                .expect("a panel kind is registered before its panels are revealed");
            match spec.placement {
                Placement::Docked => add_panel(window, id),
                Placement::Detached(width, height) => {
                    crate::workspace::dock::detached::open_panel(window, id, (width, height));
                }
            }
            id
        }
    };
    show_panel(id);
    id
}

/// Returns the place where panel `id` goes when it is added to `dock`.
///
/// The panel joins the tab group of the most recently active panel of its kind. If no panel of that
/// kind has been active, it joins the first one in layout order. Without such a panel, the panel
/// joins the focused group. The welcome panel counts as a program view here.
pub fn place_for(dock: Dock, id: PanelId) -> Place {
    let app = App::get();
    let family = |panel: PanelId| match app.panels.kind(panel) {
        // The welcome panel replaces program views until the first one opens.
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

/// Runs the `placed` hook for panel `id`'s kind after it enters main window `window`.
pub fn placed(id: PanelId, window: WindowKey) {
    let app = App::get();
    // A program view restored from the session opens its project before the view has a window.
    if app.panels.kind(id) == Some(crate::workspace::dock::panel_kinds::PROGRAM)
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

/// Shows panel `id` wherever it is by activating its tab and focusing its window.
pub fn show_panel(id: PanelId) {
    let Some(frame) = Workspaces::get().frame_of(id) else {
        return;
    };
    frame.dock.activate(id);
    if let Some(handle) = frame.handle() {
        handle.focus();
    }
}

/// Navigates the program view of `event` to its address without switching tabs or raising its
/// window.
fn reveal(event: &Reveal) {
    crate::panels::program::navigate(event.source, event.address);
}
