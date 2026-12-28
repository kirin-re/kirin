//! Default layout, Reset layout, Restore previous layout, and Welcome/Project layout switching.
//!
//! A workspace maintains two independent layouts:
//! - A **welcome layout** used when no project is open (Welcome plus any workspace-global panels
//!   such as Terminal).
//! - A **project layout** used when one or more program views are open (defaulting to three
//!   columns: Inventory on the left at 240 px, program views in the middle, Decompiler and Context
//!   on the right at 400 px).

use crate::state::App;
use crate::widgets::notifications::Tone;
use kirin_app::identity;
use kirin_app::navigation::PanelId;
use std::collections::BTreeMap;
use zdock::{DockState, Edge, Place};
use zgui::prelude::*;

use crate::panels::{bound, context, inventory, references};
use crate::workspace::dock::panel_kinds::{DECOMPILER, PROGRAM, WELCOME};
use crate::workspace::dock::workspaces::Workspaces;
use crate::workspace::frame::Workspace;
use crate::workspace::session::Layout;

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
/// Variants are declared in the order the columns are built, so the middle comes first.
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

    fn start(self, middle: Option<PanelId>) -> Place {
        match (self, middle) {
            (Self::Left, Some(middle)) => Place::Split(middle, Edge::Left),
            (Self::Right, Some(middle)) => Place::Split(middle, Edge::Right),
            _ => Place::Focused,
        }
    }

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

/// Saves the current project dock layout before the last program view leaves `workspace`.
pub fn stash_project_layout(workspace: Workspace) {
    let dock = workspace.dock();
    let has_project_panels = dock.panels().into_iter().any(requires_open_project);
    if has_project_panels {
        workspace.project_layout.set(Some(Layout::of(dock)));
    }
}

/// Placement of a workspace-global panel relative to the anchor (`welcome` or `program`) in a
/// dock tree.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum RelativePlace {
    Group,
    Split(Edge),
}

/// Returns `panel`'s placement relative to `anchor` in `state` by inspecting its serialized tree.
fn relative_place(state: &DockState, panel: PanelId, anchor: PanelId) -> Option<RelativePlace> {
    let value = serde_json::to_value(state).ok()?;
    let root = value.get("root")?;
    if root.is_null() {
        return None;
    }
    find_relative_place(root, panel, anchor)
}

fn find_relative_place(
    node: &serde_json::Value,
    panel: PanelId,
    anchor: PanelId,
) -> Option<RelativePlace> {
    if let Some(group) = node.get("group") {
        let tabs = group.get("tabs")?.as_array()?;
        let has_panel = tabs.iter().any(|id| id.as_u64() == Some(panel));
        let has_anchor = tabs.iter().any(|id| id.as_u64() == Some(anchor));
        return (has_panel && has_anchor).then_some(RelativePlace::Group);
    }
    let split = node.get("split")?;
    let children = split.get("children")?.as_array()?;
    for child in children {
        if let Some(found) = find_relative_place(child, panel, anchor) {
            return Some(found);
        }
    }
    let panel_idx = children.iter().position(|c| node_contains(c, panel))?;
    let anchor_idx = children.iter().position(|c| node_contains(c, anchor))?;
    if panel_idx == anchor_idx {
        return None;
    }
    let before = panel_idx < anchor_idx;
    let axis = split.get("axis")?.as_str()?;
    let edge = match (axis, before) {
        ("row", true) => Edge::Left,
        ("row", false) => Edge::Right,
        (_, true) => Edge::Top,
        (_, false) => Edge::Bottom,
    };
    Some(RelativePlace::Split(edge))
}

fn node_contains(node: &serde_json::Value, target: PanelId) -> bool {
    if let Some(group) = node.get("group") {
        return group
            .get("tabs")
            .and_then(|t| t.as_array())
            .is_some_and(|tabs| tabs.iter().any(|id| id.as_u64() == Some(target)));
    }
    node.get("split")
        .and_then(|s| s.get("children"))
        .and_then(|c| c.as_array())
        .is_some_and(|children| children.iter().any(|c| node_contains(c, target)))
}

fn capture_live_global(
    dock: zdock::Dock,
    anchor: Option<PanelId>,
    keep: impl Fn(PanelId) -> bool,
) -> Vec<(PanelId, Option<RelativePlace>)> {
    let saved = dock.save();
    dock.panels()
        .into_iter()
        .filter(|&panel| keep(panel))
        .map(|panel| {
            let rel = anchor.and_then(|a| relative_place(&saved, panel, a));
            (panel, rel)
        })
        .collect()
}

/// Returns one panel living in the nearest sibling subtree on `edge` relative to `anchor`.
fn neighbor_on_side(state: &DockState, anchor: PanelId, edge: Edge) -> Option<PanelId> {
    let value = serde_json::to_value(state).ok()?;
    let root = value.get("root")?;
    if root.is_null() {
        return None;
    }
    find_neighbor_on_side(root, anchor, edge)
}

fn find_neighbor_on_side(node: &serde_json::Value, anchor: PanelId, edge: Edge) -> Option<PanelId> {
    let split = node.get("split")?;
    let children = split.get("children")?.as_array()?;
    let anchor_idx = children.iter().position(|c| node_contains(c, anchor))?;
    if let Some(deeper) = find_neighbor_on_side(&children[anchor_idx], anchor, edge) {
        return Some(deeper);
    }
    let axis = split.get("axis")?.as_str()?;
    let target_idx = match (axis, edge) {
        ("row", Edge::Left) => anchor_idx.checked_sub(1),
        ("row", Edge::Right) => (anchor_idx + 1 < children.len()).then_some(anchor_idx + 1),
        ("column", Edge::Top) => anchor_idx.checked_sub(1),
        ("column", Edge::Bottom) => (anchor_idx + 1 < children.len()).then_some(anchor_idx + 1),
        _ => None,
    }?;
    first_panel(&children[target_idx])
}

fn first_panel(node: &serde_json::Value) -> Option<PanelId> {
    if let Some(group) = node.get("group") {
        let tabs = group.get("tabs")?.as_array()?;
        return group
            .get("active")
            .and_then(|id| id.as_u64())
            .or_else(|| tabs.first().and_then(|id| id.as_u64()));
    }
    node.get("split")?
        .get("children")?
        .as_array()?
        .first()
        .and_then(first_panel)
}

fn place_live_global(
    dock: zdock::Dock,
    anchor: Option<PanelId>,
    live_global: &[(PanelId, Option<RelativePlace>)],
) {
    let app = App::get();
    for &(panel, rel) in live_global {
        if app.panels.kind(panel).is_none() || Some(panel) == anchor || dock.contains(panel) {
            continue;
        }
        let place = match (rel, anchor) {
            (Some(RelativePlace::Split(edge @ (Edge::Left | Edge::Right))), Some(anchor)) => {
                let saved = dock.save();
                match neighbor_on_side(&saved, anchor, edge) {
                    Some(neighbor) => Place::Group(neighbor),
                    None => Place::Split(anchor, edge),
                }
            }
            (Some(RelativePlace::Split(edge)), Some(anchor)) => Place::Split(anchor, edge),
            (_, Some(anchor)) => Place::Group(anchor),
            (_, None) => Place::Focused,
        };
        dock.add(panel, place);
    }
}

/// Transitions `workspace` into welcome mode after its last program view closes (or at startup
/// when no program views are open).
///
/// Every panel that requires an open project is stripped across the main window and all detached
/// windows (closing any detached windows that become empty). Live workspace-global panels such as
/// Terminal keep their running sessions intact, and any saved welcome layout is restored.
pub fn enter_welcome_mode(workspace: Workspace) {
    let app = App::get();
    workspace.previous.set(None);

    // Strip project-bound panels from every detached window of this workspace.
    for detached in Workspaces::get().detached_of(workspace.key) {
        let strip: Vec<PanelId> = detached
            .frame
            .dock
            .panels()
            .into_iter()
            .filter(|panel| requires_open_project(*panel))
            .collect();
        for panel in strip {
            detached.frame.dock.remove(panel);
            crate::workspace::session::projects::after_unmount(vec![panel], move || {
                crate::workspace::session::projects::forget(panel)
            });
        }
        if detached.frame.dock.panels().is_empty() {
            crate::workspace::dock::detached::remove(detached.frame);
        }
    }

    let dock = workspace.dock();
    let live_before = dock.panels();
    let anchor = live_before
        .iter()
        .copied()
        .find(|&panel| app.panels.kind(panel) == Some(PROGRAM))
        .or_else(|| {
            live_before
                .iter()
                .copied()
                .find(|&panel| app.panels.kind(panel) == Some(WELCOME))
        });
    let live_global = capture_live_global(dock, anchor, |panel| {
        !requires_open_project(panel) && app.panels.kind(panel).is_some_and(|k| k != WELCOME)
    });
    for panel in live_before {
        if requires_open_project(panel) {
            dock.remove(panel);
            crate::workspace::session::projects::after_unmount(vec![panel], move || {
                crate::workspace::session::projects::forget(panel)
            });
        }
    }

    if let Some(stashed) = workspace.welcome_layout.get_untracked() {
        workspace.welcome_layout.set(None);
        if restore_welcome_layout(workspace, stashed, &live_global).is_ok() {
            return;
        }
    }

    let welcome = dock
        .panels()
        .into_iter()
        .find(|panel| app.panels.kind(*panel) == Some(WELCOME))
        .or_else(|| add(workspace, Role::Welcome));
    if let Some(welcome) = welcome {
        dock.activate(welcome);
    }
}

fn restore_welcome_layout(
    workspace: Workspace,
    stashed: Layout,
    live_global: &[(PanelId, Option<RelativePlace>)],
) -> Result<(), String> {
    stashed.dock.validate()?;
    let app = App::get();
    let dock = workspace.dock();

    for record in stashed.panels {
        if kind_requires_open_project(&record.kind) {
            continue;
        }
        if app.panels.kind(record.id).is_some() {
            continue;
        }
        crate::workspace::dock::panel_kinds::restore(record);
    }

    dock.load(stashed.dock)?;

    for panel in dock.panels() {
        if app.panels.kind(panel).is_none() || requires_open_project(panel) {
            dock.remove(panel);
        }
    }

    let welcome = dock
        .panels()
        .into_iter()
        .find(|panel| app.panels.kind(*panel) == Some(WELCOME))
        .or_else(|| add(workspace, Role::Welcome));

    place_live_global(dock, welcome, live_global);

    for panel in dock.panels() {
        crate::workspace::dock::shell::placed(panel, workspace.key);
    }
    if let Some(welcome) = welcome {
        dock.activate(welcome);
    }
    Ok(())
}

/// Transitions `workspace` from welcome mode into project mode around the first opened
/// `program_id`.
///
/// The current welcome layout is saved before switching, any saved project layout is restored
/// around `program_id` (falling back to the default three-column layout), and live
/// workspace-global panels keep their running sessions intact.
pub fn enter_project_mode(workspace: Workspace, program_id: PanelId) {
    let app = App::get();
    let dock = workspace.dock();
    let live_before = dock.panels();
    let in_welcome_mode = live_before
        .iter()
        .any(|panel| app.panels.kind(*panel) == Some(WELCOME))
        || !live_before.iter().copied().any(requires_open_project);
    if in_welcome_mode && !live_before.is_empty() {
        workspace.welcome_layout.set(Some(Layout::of(dock)));
    }
    workspace.previous.set(None);

    let anchor = live_before
        .iter()
        .copied()
        .find(|&panel| app.panels.kind(panel) == Some(WELCOME));
    let live_global = capture_live_global(dock, anchor, |panel| {
        panel != program_id
            && app.panels.kind(panel).is_some_and(|k| k != WELCOME)
            && !requires_open_project(panel)
    });

    if let Some(stashed) = workspace.project_layout.get_untracked() {
        workspace.project_layout.set(None);
        if restore_project_layout(workspace, program_id, stashed, &live_global).is_ok() {
            return;
        }
    }

    remove_welcome(workspace);
    if !dock.contains(program_id) {
        dock.add(program_id, Place::Focused);
    }
    crate::workspace::dock::shell::placed(program_id, workspace.key);
    ensure_program_layout(workspace);
    dock.activate(program_id);
}

fn restore_project_layout(
    workspace: Workspace,
    program_id: PanelId,
    stashed: Layout,
    live_global: &[(PanelId, Option<RelativePlace>)],
) -> Result<(), String> {
    stashed.dock.validate()?;
    let app = App::get();
    let dock = workspace.dock();
    let old_welcomes: Vec<PanelId> = dock
        .panels()
        .into_iter()
        .filter(|panel| app.panels.kind(*panel) == Some(WELCOME))
        .collect();

    let Some(program_slot) = stashed.program_slot.or_else(|| {
        stashed
            .panels
            .iter()
            .find(|record| record.kind == PROGRAM)
            .map(|record| record.id)
    }) else {
        return Err("Saved project layout has no program view slot".to_owned());
    };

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

    if dock.contains(program_slot) {
        if program_slot != program_id {
            dock.add(program_id, Place::Group(program_slot));
            dock.remove(program_slot);
        }
    } else if !dock.contains(program_id) {
        dock.add(program_id, Place::Focused);
    }

    for panel in dock.panels() {
        let kind = app.panels.kind(panel);
        if kind.is_none() || kind == Some(WELCOME) {
            dock.remove(panel);
        }
    }

    place_live_global(dock, Some(program_id), live_global);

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

/// Ensures a restored window at startup obeys the welcome/project mode invariant across its main
/// and detached windows.
pub fn reconcile_startup(workspace: Workspace) {
    if workspace.has_views() {
        remove_welcome(workspace);
    } else {
        if workspace.project_layout.get_untracked().is_none() {
            stash_project_layout(workspace);
        }
        enter_welcome_mode(workspace);
    }
}

/// Builds the default three-column layout when the first program opens without a saved project
/// layout.
///
/// Existing workspace-global panels (such as Terminal) are preserved in the middle column. If any
/// project companion panel is already present, the current layout is left intact.
pub fn ensure_program_layout(workspace: Workspace) {
    let has_companion = workspace.dock().panels().into_iter().any(|panel| {
        let kind = App::get().panels.kind(panel);
        kind != Some(PROGRAM) && requires_open_project(panel)
    });
    if !has_companion {
        lay_out_home(workspace);
    }
}

/// Removes the welcome panels from the dock.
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

/// Resets the layout. In project mode, every live panel moves to its default column and missing
/// default roles are created. In welcome mode, resets to Welcome plus any live workspace-global
/// panels.
pub fn reset(workspace: Workspace) {
    crate::workspace::dock::detached::gather(workspace);
    workspace.previous.set(Some(Layout::of(workspace.dock())));
    if workspace.has_views() {
        lay_out_home(workspace);
    } else {
        reset_welcome_layout(workspace);
    }
}

fn reset_welcome_layout(workspace: Workspace) {
    let app = App::get();
    let dock = workspace.dock();
    let mut panels: Vec<PanelId> = dock
        .panels()
        .into_iter()
        .filter(|panel| !requires_open_project(*panel))
        .collect();
    if !panels
        .iter()
        .any(|panel| app.panels.kind(*panel) == Some(WELCOME))
    {
        let id = identity::allocate();
        app.panels.insert(id, WELCOME, || ());
        panels.insert(0, id);
    }
    panels.sort_by_key(|panel| app.panels.kind(*panel) != Some(WELCOME));
    let mut state = DockState::new();
    let mut first = None;
    for panel in &panels {
        let place = first.map_or(Place::Focused, Place::Group);
        first.get_or_insert(*panel);
        state = state.with(*panel, place);
    }
    if let Err(error) = dock.load(state) {
        workspace.frame.toast(
            Tone::Error,
            tr!("workspace-layout-reset-failed", error = error.to_string()),
        );
        return;
    }
    if let Some(welcome) = first {
        dock.activate(welcome);
    }
    for panel in dock.panels() {
        crate::workspace::dock::shell::placed(panel, workspace.key);
    }
}

/// Creates the missing default roles and puts every panel in its column of the default project
/// layout.
fn lay_out_home(workspace: Workspace) {
    let dock = workspace.dock();
    let mut missing = vec![Role::Inventory, Role::Decompiler, Role::Context];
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
    panels.sort_by_key(|(id, role)| {
        let first = match role {
            Some(Role::Decompiler) => true,
            None => app.panels.kind(*id) == Some(PROGRAM),
            _ => false,
        };
        (Column::of(*role), !first)
    });
    let mut state = DockState::new();
    let mut firsts: BTreeMap<Column, PanelId> = BTreeMap::new();
    for (id, role) in &panels {
        if *role == Some(Role::Welcome) {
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
    for panel in dock.panels() {
        if app.panels.kind(panel).is_none()
            || (!workspace.has_views() && requires_open_project(panel))
        {
            dock.remove(panel);
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_place_tracks_group_and_split_edges() {
        let anchor = 1;
        let terminal = 2;

        let grouped = DockState::new()
            .with(anchor, Place::Focused)
            .with(terminal, Place::Group(anchor));
        assert_eq!(
            relative_place(&grouped, terminal, anchor),
            Some(RelativePlace::Group)
        );

        for edge in [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom] {
            let split = DockState::new()
                .with(anchor, Place::Focused)
                .with(terminal, Place::Split(anchor, edge));
            assert_eq!(
                relative_place(&split, terminal, anchor),
                Some(RelativePlace::Split(edge))
            );
        }
    }

    #[test]
    fn neighbor_on_side_finds_adjacent_columns() {
        let inventory = 1;
        let program = 2;
        let decompiler = 3;
        let state = DockState::new()
            .with(program, Place::Focused)
            .with(inventory, Place::Split(program, Edge::Left))
            .with(decompiler, Place::Split(program, Edge::Right));

        assert_eq!(
            neighbor_on_side(&state, program, Edge::Left),
            Some(inventory)
        );
        assert_eq!(
            neighbor_on_side(&state, program, Edge::Right),
            Some(decompiler)
        );
        assert_eq!(neighbor_on_side(&state, program, Edge::Top), None);
        assert_eq!(neighbor_on_side(&state, program, Edge::Bottom), None);
    }
}
