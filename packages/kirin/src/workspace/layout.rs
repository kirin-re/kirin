//! Builds the default layout and implements Reset layout, Restore previous layout and opening
//! panels of the default roles.
//!
//! The default layout has three columns. The Inventory is on the left at 240 px and the program
//! views (or the welcome panel) are in the middle. The Decompiler and Context panels share a tab
//! group on the right at 400 px, with the Decompiler first.

use crate::state::App;
use crate::widgets::alerts::Tone;
use kirin_app::identity;
use kirin_app::navigation::PanelId;
use kirin_dock::{DockState, Edge, Place};
use std::collections::BTreeMap;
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

/// Column of the default layout that a panel goes to, in the order the columns are built.
#[derive(Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Column {
    Middle,
    Left,
    Right,
}

impl Column {
    fn of(role: Option<Role>) -> Self {
        match role {
            Some(Role::Inventory) => Self::Left,
            Some(Role::Context | Role::References | Role::Decompiler) => Self::Right,
            Some(Role::Welcome) | None => Self::Middle,
        }
    }

    /// Returns where the first panel of this column goes, beside the first panel of the middle.
    fn start(self, middle: Option<PanelId>) -> Place {
        match (self, middle) {
            (Self::Left, Some(middle)) => Place::Split(middle, Edge::Left),
            (Self::Right, Some(middle)) => Place::Split(middle, Edge::Right),
            _ => Place::Focused,
        }
    }

    /// Returns the column's width in CSS pixels, or `None` for the middle, which takes the rest.
    fn width(self) -> Option<f64> {
        match self {
            Self::Left => Some(240.0),
            Self::Right => Some(400.0),
            Self::Middle => None,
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

/// Adds a new panel of `role` to the dock of `workspace` and returns its id.
///
/// The panel joins a panel of the same kind, or the focused tab group (see
/// [`crate::workspace::shell::add_panel`]).
///
/// The new panel follows the window's program view.
pub fn add(workspace: Workspace, role: Role) -> Option<PanelId> {
    let app = App::get();
    let id = match role {
        Role::Inventory => crate::panels::sidebar::add_panel(
            app,
            crate::panels::sidebar::Role::Inventory,
            workspace.key,
        ),
        Role::Context => crate::panels::sidebar::add_panel(
            app,
            crate::panels::sidebar::Role::Context,
            workspace.key,
        ),
        Role::References => crate::panels::sidebar::add_panel(
            app,
            crate::panels::sidebar::Role::References,
            workspace.key,
        ),
        Role::Decompiler => crate::panels::decompiler::add(app, &workspace.invocation(None)),
        Role::Welcome => {
            let id = identity::allocate();
            app.panels.insert(id, WELCOME, || ());
            crate::workspace::shell::add_panel(workspace.key, id);
            id
        }
    };
    app.panels.kind(id).map(|_| id)
}

/// Lays out a new window's dock: the welcome panel between the default panels.
pub fn default_layout(workspace: Workspace) {
    workspace
        .dock()
        .load(DockState::new())
        .expect("an empty layout is valid");
    lay_out_home(workspace);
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
/// The layout before is kept for Restore previous layout.
pub fn reset(workspace: Workspace) {
    crate::workspace::detached::gather(workspace);
    workspace.previous.set(Some(Layout::of(workspace.dock())));
    lay_out_home(workspace);
}

/// Creates the missing default roles and puts every panel in its column of the default layout.
///
/// The Inventory goes to the left column, the Decompiler, Context and References to the right one,
/// and everything else to the middle.
fn lay_out_home(workspace: Workspace) {
    let dock = workspace.dock();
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
    // Columns from the middle out, program views first in the middle and decompilers first on
    // the right.
    panels.sort_by_key(|(id, role)| {
        let first = match role {
            Some(Role::Decompiler) => true,
            None => app.panels.kind(*id) == Some(PROGRAM),
            _ => false,
        };
        (Column::of(*role), !first)
    });
    let mut state = DockState::new();
    // The first panel of each column, which the others join.
    let mut firsts: BTreeMap<Column, PanelId> = BTreeMap::new();
    for (id, role) in &panels {
        if *role == Some(Role::Welcome) && has_views {
            dock.remove(*id);
            let id = *id;
            crate::workspace::projects::after_unmount(move || app.panels.remove(id));
            continue;
        }
        let column = Column::of(*role);
        let place = match firsts.get(&column) {
            Some(first) => Place::Group(*first),
            None => column.start(firsts.get(&Column::Middle).copied()),
        };
        firsts.entry(column).or_insert(*id);
        state = state.with(*id, place);
    }
    for (column, first) in &firsts {
        if let Some(width) = column.width() {
            state = state.with_length(*first, width);
        }
    }
    let shown_right = firsts.get(&Column::Right).copied();
    if let Err(error) = dock.load(state) {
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
            dock.add(panel, crate::workspace::shell::place_for(dock, panel));
        } else {
            crate::workspace::projects::after_unmount(move || {
                crate::workspace::projects::forget(panel)
            });
        }
    }
    workspace.previous.set(None);
}

/// Adds a new panel of `role`, or tells the user that this build lacks it.
pub fn open(workspace: Workspace, role: Role) {
    if add(workspace, role).is_none() {
        workspace
            .frame
            .toast(Tone::Info, "This panel is not available in this build yet.");
    }
}
