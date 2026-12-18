//! Default layout, Reset layout, Restore previous layout, and the saved layout of a main window.
//!
//! The default layout has three columns. The Inventory is on the left at 240 px. The program views
//! (or the welcome panel) are in the middle. The Decompiler and Context panels share a tab group on
//! the right at 400 px with the Decompiler first, and any References panel joins them.

use crate::state::App;
use crate::widgets::notifications::Tone;
use kirin_app::identity;
use kirin_app::navigation::PanelId;
use std::collections::BTreeMap;
use zdock::{DockState, Edge, Place};
use zgui::prelude::*;

use crate::panels::{bound, context, inventory, references};
use crate::workspace::dock::panel_kinds::{DECOMPILER, PROGRAM, WELCOME};
use crate::workspace::frame::Workspace;
use crate::workspace::session::{Layout, PanelRecord};

/// Panel kinds that have a default placement in the layout.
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
/// Variants are declared in the order the columns are built, so the middle comes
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

    /// Returns where this column's first panel goes relative to the middle column's first panel.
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
        inventory::KIND => Some(Role::Inventory),
        context::KIND => Some(Role::Context),
        references::KIND => Some(Role::References),
        _ => None,
    }
}

/// Adds a new panel of `role` to the dock of `workspace` and returns its ID.
///
/// The panel joins a panel of the same kind, or the focused tab group (see
/// [`crate::workspace::dock::shell::add_panel`]). The new panel follows the active program view of the
/// window.
pub fn add(workspace: Workspace, role: Role) -> Option<PanelId> {
    let app = App::get();
    let id = match role {
        Role::Inventory => bound::add(&inventory::kind(), workspace.key),
        Role::Context => bound::add(&context::kind(), workspace.key),
        Role::References => bound::add(&references::kind(), workspace.key),
        Role::Decompiler => crate::panels::decompiler::add(&workspace.invocation(None)),
        Role::Welcome => {
            let id = identity::allocate();
            app.panels.insert(id, WELCOME, || ());
            crate::workspace::dock::shell::add_panel(workspace.key, id);
            id
        }
    };
    app.panels.kind(id).map(|_| id)
}

/// Lays out the dock of a new window.
///
/// A window without open program views starts with only the welcome panel so it fills the dock
/// until a program is opened.
pub fn default_layout(workspace: Workspace) {
    workspace
        .dock()
        .load(DockState::new())
        .expect("an empty layout is valid");
    if workspace.has_views() {
        lay_out_home(workspace);
    } else {
        add(workspace, Role::Welcome);
    }
}

fn kind_requires_open_project(kind: &str) -> bool {
    App::get()
        .panels
        .spec_untracked(kind)
        .is_some_and(|spec| spec.requires_open_project)
}

/// Returns `true` if panel `id` requires an open project.
pub fn requires_open_project(id: PanelId) -> bool {
    App::get()
        .panels
        .kind(id)
        .is_some_and(kind_requires_open_project)
}

/// Stashes the current program layout and strips program-bound companion panels from the dock so
/// the welcome screen only shows workspace-global panels (such as Welcome and Terminal).
pub fn stash_and_strip_program_panels(workspace: Workspace) {
    let app = App::get();
    let dock = workspace.dock();
    let program_panels: Vec<PanelId> = dock
        .panels()
        .into_iter()
        .filter(|panel| requires_open_project(*panel))
        .collect();
    if program_panels.is_empty() {
        return;
    }
    workspace.program_layout.set(Some(Layout::of(dock)));
    for panel in program_panels {
        dock.remove(panel);
        crate::workspace::session::projects::after_unmount(vec![panel], move || {
            app.panels.remove(panel)
        });
    }
}

/// Restores a stashed program layout around `program_id`, or builds the default three-column
/// layout if none was stashed.
///
/// Any live workspace-global panels (such as Terminal) remain open with their sessions intact.
pub fn restore_or_ensure_program_layout(workspace: Workspace, program_id: PanelId) {
    if let Some(stashed) = workspace.program_layout.get_untracked() {
        workspace.program_layout.set(None);
        if restore_stashed_program_layout(workspace, program_id, stashed).is_ok() {
            return;
        }
    }
    remove_welcome(workspace);
    ensure_program_layout(workspace);
    workspace.dock().activate(program_id);
}

fn restore_stashed_program_layout(
    workspace: Workspace,
    program_id: PanelId,
    stashed: Layout,
) -> Result<(), String> {
    stashed.dock.validate()?;
    let app = App::get();
    let dock = workspace.dock();
    let live_before = dock.panels();
    let welcome_in_stash = stashed
        .panels
        .iter()
        .find(|record| record.kind == WELCOME)
        .map(|record| record.id);
    let old_welcomes: Vec<PanelId> = live_before
        .iter()
        .copied()
        .filter(|panel| app.panels.kind(*panel) == Some(WELCOME))
        .collect();

    for record in stashed.panels {
        if matches!(record.kind.as_str(), WELCOME | PROGRAM) {
            continue;
        }
        if app.panels.kind(record.id).is_some() {
            continue;
        }
        if kind_requires_open_project(&record.kind) {
            crate::workspace::dock::panel_kinds::restore(record);
        }
    }

    dock.load(stashed.dock)?;
    if let Some(old_welcome) = welcome_in_stash
        && dock.contains(old_welcome)
    {
        dock.add(program_id, Place::Group(old_welcome));
        dock.remove(old_welcome);
    } else if !dock.contains(program_id) {
        dock.add(program_id, Place::Focused);
    }

    for panel in dock.panels() {
        let kind = app.panels.kind(panel);
        if kind.is_none() || kind == Some(WELCOME) {
            dock.remove(panel);
        }
    }

    for panel in live_before {
        if !dock.contains(panel)
            && let Some(kind) = app.panels.kind(panel)
            && kind != WELCOME
        {
            dock.add(panel, Place::Group(program_id));
        }
    }

    for panel in dock.panels() {
        crate::workspace::dock::shell::placed(panel, workspace.key);
    }

    for panel in old_welcomes {
        crate::workspace::session::projects::after_unmount(vec![panel], move || {
            app.panels.remove(panel)
        });
    }

    dock.activate(program_id);
    Ok(())
}

/// Builds the default three-column layout when the first program opens in a welcome-only dock.
///
/// Existing non-program panels (such as a terminal) are preserved in the middle column. If any
/// companion panel is already present, the user's current layout is left intact.
pub fn ensure_program_layout(workspace: Workspace) {
    let has_companion = workspace
        .dock()
        .panels()
        .into_iter()
        .any(requires_open_project);
    if !has_companion {
        lay_out_home(workspace);
    }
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
            crate::workspace::session::projects::after_unmount(vec![panel], move || {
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
    crate::workspace::dock::detached::gather(workspace);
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
            crate::workspace::session::projects::after_unmount(vec![id], move || {
                app.panels.remove(id)
            });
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
        crate::workspace::dock::shell::placed(panel, workspace.key);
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
            dock.add(panel, crate::workspace::dock::shell::place_for(dock, panel));
        } else {
            crate::workspace::session::projects::after_unmount(vec![panel], move || {
                crate::workspace::session::projects::forget(panel)
            });
        }
    }
    workspace.previous.set(None);
}
