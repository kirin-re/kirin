//! Default layout, Reset layout, Restore previous layout, and the saved layout of a main window.
//!
//! The default layout has three columns. The Inventory is on the left at 240 px. The program views
//! (or the welcome panel) are in the middle. The Decompiler and Context panels share a tab group on
//! the right at 400 px with the Decompiler first, and any References panel joins them.

use crate::state::App;
use crate::widgets::alerts::Tone;
use kirin_app::identity;
use kirin_app::navigation::PanelId;
use std::collections::BTreeMap;
use zdock::{DockState, Edge, Place};
use zgui::prelude::*;

use crate::workspace::frame::Workspace;
use crate::workspace::panel_kinds::{CONTEXT, DECOMPILER, INVENTORY, PROGRAM, REFERENCES, WELCOME};
use crate::workspace::session::{Layout, PanelRecord};

/// Panels for which a layout has a default place.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum Role {
    Inventory,
    Context,
    References,
    Decompiler,
    Welcome,
}

/// Column of the default layout. A panel goes to a column based on its role.
///
/// The variants are declared in the order in which the columns are built, so the middle comes
/// first.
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

    /// Returns the place of the first panel of this column beside the first panel of the middle.
    fn start(self, middle: Option<PanelId>) -> Place {
        match (self, middle) {
            (Self::Left, Some(middle)) => Place::Split(middle, Edge::Left),
            (Self::Right, Some(middle)) => Place::Split(middle, Edge::Right),
            _ => Place::Focused,
        }
    }

    /// Returns the width of the column in CSS pixels, or `None` for the middle, which takes the
    /// rest.
    fn width(self) -> Option<f64> {
        match self {
            Self::Left => Some(240.0),
            Self::Right => Some(400.0),
            Self::Middle => None,
        }
    }
}

/// Returns the role of an existing panel, or `None` if the panel has no default role.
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

/// Adds a new panel of `role` to the dock of `workspace` and returns its ID.
///
/// The panel joins a panel of the same kind, or the focused tab group (see
/// [`crate::workspace::shell::add_panel`]). The new panel follows the active program view of the
/// window.
pub fn add(workspace: Workspace, role: Role) -> Option<PanelId> {
    let app = App::get();
    let id = match role {
        Role::Inventory => crate::panels::sidebar::add_panel(
            crate::panels::sidebar::Role::Inventory,
            workspace.key,
        ),
        Role::Context => {
            crate::panels::sidebar::add_panel(crate::panels::sidebar::Role::Context, workspace.key)
        }
        Role::References => crate::panels::sidebar::add_panel(
            crate::panels::sidebar::Role::References,
            workspace.key,
        ),
        Role::Decompiler => crate::panels::decompiler::add(&workspace.invocation(None)),
        Role::Welcome => {
            let id = identity::allocate();
            app.panels.insert(id, WELCOME, || ());
            crate::workspace::shell::add_panel(workspace.key, id);
            id
        }
    };
    app.panels.kind(id).map(|_| id)
}

/// Lays out the dock of a new window with the welcome panel between the default panels.
pub fn default_layout(workspace: Workspace) {
    workspace
        .dock()
        .load(DockState::new())
        .expect("an empty layout is valid");
    lay_out_home(workspace);
}

/// Returns the layout of main window `workspace` in the form that the session saves.
///
/// The session cannot reopen the program view of an untitled project, so that view is left out.
/// If no program view of the window is saved, the first view left out is saved as a welcome panel
/// in its place. Without it, the tab group of the view would be dropped when the session is
/// restored, and the next program view would open beside a sidebar panel instead of in the middle.
pub fn saved(workspace: Workspace) -> Layout {
    let app = App::get();
    let dock = workspace.dock();
    let mut layout = Layout::of(dock);
    if layout
        .panels
        .iter()
        .any(|record| matches!(record.kind.as_str(), PROGRAM | WELCOME))
    {
        return layout;
    }
    let unsaved = dock.panels().into_iter().find(|id| {
        app.panels.kind(*id) == Some(PROGRAM) && !layout.panels.iter().any(|r| r.id == *id)
    });
    if let Some(id) = unsaved
        && let Some(state) = app.panels.spec(WELCOME).and_then(|spec| (spec.save)(id))
    {
        layout.panels.push(PanelRecord {
            id,
            kind: WELCOME.to_owned(),
            state,
        });
    }
    layout
}

/// Removes the welcome panels from the center, where the first program view replaces them.
pub fn remove_welcome(workspace: Workspace) {
    let app = App::get();
    for panel in workspace.dock().panels() {
        if app.panels.kind(panel) == Some(WELCOME) {
            workspace.dock().remove(panel);
            crate::workspace::projects::after_unmount(vec![panel], move || {
                app.panels.remove(panel)
            });
        }
    }
}

/// Resets the layout. Every live panel is moved to its default place, and missing default roles are
/// created.
///
/// The previous layout is kept for Restore previous layout.
pub fn reset(workspace: Workspace) {
    crate::workspace::detached::gather(workspace);
    workspace.previous.set(Some(Layout::of(workspace.dock())));
    lay_out_home(workspace);
}

/// Creates the missing default roles and puts every panel in its column of the default layout.
///
/// The Inventory goes to the left column, the Decompiler, Context, and References go to the right
/// column, and everything else goes to the middle.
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
    // Within each column, program views and decompilers sort first so that one of them is the first
    // panel of the column.
    panels.sort_by_key(|(id, role)| {
        let first = match role {
            Some(Role::Decompiler) => true,
            None => app.panels.kind(*id) == Some(PROGRAM),
            _ => false,
        };
        (Column::of(*role), !first)
    });
    let mut state = DockState::new();
    // First panel of each column, which the others join.
    let mut firsts: BTreeMap<Column, PanelId> = BTreeMap::new();
    for (id, role) in &panels {
        if *role == Some(Role::Welcome) && has_views {
            dock.remove(*id);
            let id = *id;
            crate::workspace::projects::after_unmount(vec![id], move || app.panels.remove(id));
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
        workspace.frame.toast(
            Tone::Error,
            tr!("workspace-layout-reset-failed", error = error.to_string()),
        );
        return;
    }
    if let Some(decompiler) = shown_right {
        dock.activate(decompiler);
    }
    for panel in dock.panels() {
        crate::workspace::shell::placed(panel, workspace.key);
    }
}

/// Restores the layout from before the last reset and keeps only the panels that are still open.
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
            tr!("workspace-layout-restore-failed", error = error.to_string()),
        );
        return;
    }
    // A panel that no longer exists is removed from the arrangement.
    for panel in dock.panels() {
        if app.panels.kind(panel).is_none() {
            dock.remove(panel);
        }
    }
    // A live panel missing from the restored layout is forgotten, except a program view, which is
    // placed in the center.
    for panel in live {
        if dock.contains(panel) {
            continue;
        }
        if app.panels.kind(panel) == Some(PROGRAM) {
            dock.add(panel, crate::workspace::shell::place_for(dock, panel));
        } else {
            crate::workspace::projects::after_unmount(vec![panel], move || {
                crate::workspace::projects::forget(panel)
            });
        }
    }
    workspace.previous.set(None);
}
