//! Builds the default layout and implements Reset layout, Restore previous layout and adding
//! sidebar panels.
//!
//! By default, the Inventory sits on the left at 240 px and the program views (or the welcome
//! panel) fill the center. The Decompiler and Context panels share a tab group on the right at 400
//! px, with the Decompiler first.

use crate::state::App;
use crate::widgets::alerts::Tone;
use crate::workspace::shell::Placement;
use kirin_app::identity;
use kirin_app::navigation::PanelId;
use kirin_dock::{DockState, Place, Side};
use zgui::prelude::*;

use crate::workspace::frame::Workspace;
use crate::workspace::panel_kinds::{CONTEXT, DECOMPILER, INVENTORY, PROGRAM, REFERENCES, WELCOME};
use crate::workspace::session::Layout;

/// The panels a layout has a home for.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum Role {
    Inventory,
    Context,
    References,
    Decompiler,
    Welcome,
}

impl Role {
    /// Returns the side where the role lives.
    pub fn side(self) -> Option<Side> {
        match self {
            Self::Inventory => Some(Side::Left),
            Self::Context | Self::References | Self::Decompiler => Some(Side::Right),
            Self::Welcome => None,
        }
    }

    fn placement(self) -> Placement {
        match self.side() {
            Some(Side::Left) => Placement::Left,
            Some(Side::Right) => Placement::Right,
            Some(Side::Bottom) => Placement::Bottom,
            None => Placement::Center,
        }
    }
}

/// Returns the role of an existing panel.
pub fn role_of(id: PanelId) -> Option<Role> {
    match App::get().panels.kind(id)? {
        WELCOME => Some(Role::Welcome),
        DECOMPILER => Some(Role::Decompiler),
        INVENTORY => Some(Role::Inventory),
        CONTEXT => Some(Role::Context),
        REFERENCES => Some(Role::References),
        _ => None,
    }
}

/// Adds a new panel of `role` to the dock of `workspace`, in the place panels of that role usually
/// go, and returns its id.
///
/// The new panel follows the window's program view.
pub fn add(workspace: Workspace, role: Role) -> Option<PanelId> {
    let app = App::get();
    let id = match role {
        Role::Inventory => crate::panels::sidebar::add_panel(
            app,
            crate::panels::sidebar::Role::Inventory,
            workspace.key,
            role.placement(),
        ),
        Role::Context => crate::panels::sidebar::add_panel(
            app,
            crate::panels::sidebar::Role::Context,
            workspace.key,
            role.placement(),
        ),
        Role::References => crate::panels::sidebar::add_panel(
            app,
            crate::panels::sidebar::Role::References,
            workspace.key,
            role.placement(),
        ),
        Role::Decompiler => crate::panels::decompiler::add(app, &workspace.invocation(None)),
        Role::Welcome => {
            let id = identity::allocate();
            app.panels.insert(id, WELCOME, || ());
            crate::workspace::shell::add_panel(workspace.key, id, Placement::Center);
            id
        }
    };
    app.panels.kind(id).map(|_| id)
}

/// Lays out a new window's dock: the welcome panel in the center, the sidebars around it.
pub fn default_layout(workspace: Workspace) {
    let dock = workspace.dock();
    let _ = dock.reset(DockState::new());
    dock.set_side_size(Side::Left, 240.0);
    dock.set_side_size(Side::Right, 400.0);
    add(workspace, Role::Welcome);
    add(workspace, Role::Inventory);
    let decompiler = add(workspace, Role::Decompiler);
    add(workspace, Role::Context);
    if let Some(decompiler) = decompiler {
        dock.activate(decompiler);
    }
}

/// Removes the welcome panels from the center, which the first program view replaces.
pub fn remove_welcome(workspace: Workspace) {
    let app = App::get();
    for panel in workspace.dock().panels() {
        if app.panels.kind(panel) == Some(WELCOME) {
            workspace.dock().remove(panel);
            crate::workspace::projects::after_unmount(move || app.panels.remove(panel));
        }
    }
}

/// Resets the layout: every live panel goes home, and missing default roles are created.
///
/// Home is the Inventory on the left, the Decompiler and Context on the right, and everything else
/// in the center. The layout before is kept for Restore previous layout.
pub fn reset(workspace: Workspace) {
    crate::workspace::detached::gather(workspace);
    let dock = workspace.dock();
    workspace.previous.set(Some(Layout::of(dock)));
    let has_views = workspace.has_views();
    let mut missing = vec![Role::Inventory, Role::Decompiler, Role::Context];
    if !has_views {
        missing.push(Role::Welcome);
    }
    for panel in dock.panels() {
        if let Some(role) = role_of(panel) {
            missing.retain(|m| *m != role);
        }
    }
    for role in missing {
        add(workspace, role);
    }
    let app = App::get();
    let mut panels: Vec<(PanelId, Option<Role>)> = dock
        .panels()
        .into_iter()
        .map(|id| (id, role_of(id)))
        .collect();
    // Program views first in the center, decompilers first on the right.
    panels.sort_by_key(|(id, role)| match role {
        Some(Role::Decompiler) => 0,
        None if app.panels.kind(*id) == Some(PROGRAM) => 0,
        _ => 1,
    });
    let mut state = DockState::new()
        .with_side_size(Side::Left, 240.0)
        .with_side_size(Side::Right, 400.0);
    let mut right: Option<PanelId> = None;
    let mut shown_right = None;
    for (id, role) in &panels {
        if *role == Some(Role::Welcome) && has_views {
            dock.remove(*id);
            let id = *id;
            crate::workspace::projects::after_unmount(move || app.panels.remove(id));
            continue;
        }
        let place = match role.and_then(Role::side) {
            Some(Side::Right) => match right {
                Some(anchor) => Place::Group(anchor),
                None => {
                    right = Some(*id);
                    shown_right = Some(*id);
                    Place::Side(Side::Right)
                }
            },
            Some(side) => Place::Side(side),
            None => Place::Center,
        };
        state = state.with(*id, place);
    }
    if let Err(error) = dock.reset(state) {
        workspace
            .frame
            .toast(Tone::Error, format!("Could not reset the layout: {error}"));
        return;
    }
    if let Some(decompiler) = shown_right {
        dock.activate(decompiler);
    }
    for panel in dock.panels() {
        crate::workspace::shell::placed(panel, workspace.key);
    }
}

/// Restores the layout from before the last reset, keeping only the panels that are still open.
///
/// Panels that the reset created are closed again.
pub fn restore(workspace: Workspace) {
    let Some(previous) = workspace.previous.get_untracked() else {
        return;
    };
    let app = App::get();
    let dock = workspace.dock();
    let live = dock.panels();
    if let Err(error) = dock.load(previous.dock) {
        workspace.frame.toast(
            Tone::Error,
            format!("Could not restore the previous layout: {error}"),
        );
        return;
    }
    // Closed since: gone from the arrangement.
    for panel in dock.panels() {
        if app.panels.kind(panel).is_none() {
            dock.remove(panel);
        }
    }
    // Opened since: program views stay, in the center; what the reset made goes.
    for panel in live {
        if dock.contains(panel) {
            continue;
        }
        if app.panels.kind(panel) == Some(PROGRAM) {
            dock.add(panel, Place::Center);
        } else {
            crate::workspace::projects::after_unmount(move || {
                crate::workspace::projects::forget(panel)
            });
        }
    }
    workspace.previous.set(None);
}

/// Adds a new panel of `role` to its home sidebar, opening a collapsed one.
pub fn open_in_sidebar(workspace: Workspace, role: Role) {
    // A sidebar removed when it emptied comes back at its default width.
    if let Some(side) = role.side()
        && !workspace.dock().has_side(side)
    {
        workspace.dock().set_side_size(side, side.default_size());
    }
    if add(workspace, role).is_none() {
        workspace
            .frame
            .toast(Tone::Info, "This panel is not available in this build yet.");
    }
}
