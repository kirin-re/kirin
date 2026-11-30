//! Tab navigation: switching tabs from the keyboard (in bar order or by
//! position), closing them with a key or a middle click, and the recent
//! order the tab search lists them in.
//!
//! The dock tells only its tab-bar renderer which group holds a panel, so the
//! skin records each group as its bar renders (`record`) and the commands
//! here act on those records.
use crate::Workspace;
use gpui_kit::{component::dock::*, *};
use std::collections::HashMap;

#[derive(Default)]
struct Tabs {
    /// The group holding each panel, as last rendered.
    groups: HashMap<PanelId, TabGroupContext>,
    /// The active panel of each group, as last rendered.
    active: HashMap<NodeId, PanelId>,
    /// Panels alone in their group, whose header has a title, not tabs.
    alone: std::collections::HashSet<PanelId>,
    /// Panels whose tab shows a close button, as last rendered.
    closable: std::collections::HashSet<PanelId>,
    /// Panels by when they were last active, most recent first.
    recent: Vec<PanelId>,
    /// The tab search built for a group's active panel, until that panel's
    /// title suffix takes it (see `stash_search`).
    search: Option<(PanelId, AnyElement)>,
}
impl Global for Tabs {}

/// The text of a panel's tab, for the list of a group's tabs.
pub fn label(panel: &std::sync::Arc<dyn BasePanelView>, cx: &App) -> SharedString {
    let view = panel.view();
    if let Ok(program) = view
        .clone()
        .downcast::<crate::program_panel::ProgramPanel>()
    {
        return program.read(cx).tab_label(cx).0.into();
    }
    if let Ok(companion) = view
        .clone()
        .downcast::<crate::companion_panel::CompanionPanel>()
    {
        return companion.read(cx).tab_label().into();
    }
    if let Ok(decompiler) = view
        .clone()
        .downcast::<crate::decompiler_panel::DecompilerPanel>()
    {
        return decompiler.read(cx).tab_label().into();
    }
    if let Ok(unavailable) = view
        .clone()
        .downcast::<crate::unavailable_panel::UnavailablePanel>()
    {
        return unavailable.read(cx).tab_label().into();
    }
    if view
        .downcast::<crate::welcome_panel::WelcomePanel>()
        .is_ok()
    {
        return "Welcome".into();
    }
    panel.panel_name(cx).into()
}

/// What a tab shows, under its name in the tab search: the project of a
/// file of a multi-file project, the file of a single-file one.
pub fn detail(panel: &std::sync::Arc<dyn BasePanelView>, cx: &App) -> Option<SharedString> {
    let program = panel
        .view()
        .downcast::<crate::program_panel::ProgramPanel>()
        .ok()?;
    let program = program.read(cx);
    let name = &program.view.program.name;
    let project = crate::panel_hub::hub(cx)
        .read(cx)
        .knowledge
        .get(&program.view.program.image)?;
    let detail = if project.images.len() > 1 {
        format!("in {}", project.title())
    } else if project.title() != *name {
        name.clone()
    } else {
        return None;
    };
    Some(detail.into())
}

/// Builds the tab search for the group's active panel, which its title
/// suffix shows left of the group's controls. Built here, before the dock
/// renders that suffix: the dock does so while updating the panel, and the
/// search reads every panel of the group.
pub fn stash_search(group: &TabGroupContext, window: &mut Window, cx: &mut App) {
    let search = (visible(group, cx).len() >= 2 && !group.is_collapsed())
        .then(|| group.active_panel().map(|panel| panel.panel_id(cx)))
        .flatten()
        .map(|panel| (panel, crate::tab_search::button(group, window, cx)));
    cx.default_global::<Tabs>().search = search;
}

/// The tab search stashed for `panel`, once.
pub fn take_search(panel: EntityId, cx: &mut App) -> Option<AnyElement> {
    if !cx.has_global::<Tabs>() {
        return None;
    }
    let tabs = cx.global_mut::<Tabs>();
    match tabs.search.take() {
        Some((id, search)) if id == PanelId::from(panel) => Some(search),
        other => {
            tabs.search = other;
            None
        }
    }
}

/// Panels by when they were last active, most recent first.
pub fn recent(cx: &App) -> Vec<PanelId> {
    cx.try_global::<Tabs>()
        .map(|tabs| tabs.recent.clone())
        .unwrap_or_default()
}

/// Notes the group a tab bar is drawing, and its active tab.
pub fn record(group: &TabGroupContext, cx: &mut App) {
    cx.default_global::<Tabs>();
    let ids: Vec<PanelId> = group.panels().iter().map(|p| p.panel_id(cx)).collect();
    let active = group.active_panel().map(|p| p.panel_id(cx));
    // Read here, not while a tab's title renders: the dock renders a title
    // while updating its panel, which closability may read. A group showing
    // one panel has a header, not tabs: its close button is the header's,
    // at the right edge, and its title has none.
    let alone = group.panels().iter().filter(|p| p.visible(cx)).count() == 1;
    let closable: Vec<bool> = group
        .panels()
        .iter()
        .zip(&ids)
        .map(|(panel, id)| {
            !alone
                && !group.is_collapsed()
                && (group.is_panel_closable(*id, cx) || is_program(panel))
        })
        .collect();
    let tabs = cx.global_mut::<Tabs>();
    for (id, closable) in ids.iter().zip(closable) {
        tabs.groups.insert(*id, group.clone());
        if alone {
            tabs.alone.insert(*id);
        } else {
            tabs.alone.remove(id);
        }
        if closable {
            tabs.closable.insert(*id);
        } else {
            tabs.closable.remove(id);
        }
    }
    if let Some(active) = active
        && tabs.active.insert(group.node(), active) != Some(active)
    {
        tabs.recent.retain(|id| *id != active);
        tabs.recent.insert(0, active);
    }
}

/// Whether a panel's tab is its group's active one, and whether it may be
/// closed, as its tab bar last recorded.
pub fn tab_state(panel: EntityId, cx: &App) -> (bool, bool) {
    let Some(tabs) = cx.try_global::<Tabs>() else {
        return (false, false);
    };
    let id = PanelId::from(panel);
    let active = tabs
        .groups
        .get(&id)
        .is_some_and(|group| tabs.active.get(&group.node()) == Some(&id));
    (active, tabs.closable.contains(&id))
}

/// Whether `panel` is alone in its group, as last rendered.
pub fn alone(panel: EntityId, cx: &App) -> bool {
    cx.try_global::<Tabs>()
        .is_some_and(|tabs| tabs.alone.contains(&PanelId::from(panel)))
}

/// The group of the focused panel, with that panel's id.
fn focused_group(window: &Window, cx: &App) -> Option<(PanelId, TabGroupContext)> {
    let tabs = cx.try_global::<Tabs>()?;
    tabs.groups.iter().find_map(|(id, group)| {
        let panel = group.panels().iter().find(|p| p.panel_id(cx) == *id)?;
        panel
            .focus_handle(cx)
            .contains_focused(window, cx)
            .then(|| (*id, group.clone()))
    })
}

/// The group to act on: the focused one, else the program views'.
fn current_group(window: &Window, cx: &App) -> Option<TabGroupContext> {
    if let Some((_, group)) = focused_group(window, cx) {
        return Some(group);
    }
    let tabs = cx.try_global::<Tabs>()?;
    let hub = crate::panel_hub::hub(cx).read(cx);
    let view = hub
        .sources
        .last_active
        .get(&crate::workspaces::id(window))
        .and_then(|id| hub.views.get(id))
        .and_then(|view| view.upgrade())?;
    tabs.groups.get(&PanelId::from(view.entity_id())).cloned()
}

/// The panel a window command acts on: the focused one, else the active
/// tab of the program views' group.
pub(crate) fn command_panel(window: &Window, cx: &App) -> Option<PanelId> {
    focused_group(window, cx)
        .map(|(panel, _)| panel)
        .or_else(|| {
            current_group(window, cx).and_then(|group| Some(group.active_panel()?.panel_id(cx)))
        })
}

/// The group's tabs that are shown, by index into its panels.
fn visible(group: &TabGroupContext, cx: &App) -> Vec<usize> {
    group
        .panels()
        .iter()
        .enumerate()
        .filter(|(_, p)| p.visible(cx))
        .map(|(ix, _)| ix)
        .collect()
}

/// Activates and focuses the group's tab at `ix`.
pub fn activate(group: &TabGroupContext, ix: usize, window: &mut Window, cx: &mut App) {
    let Some(panel) = group.panels().get(ix).cloned() else {
        return;
    };
    group.select_tab(ix, window, cx);
    let focus = panel.focus_handle(cx);
    window.focus(&focus, cx);
}

/// Whether a panel is a program view, which closes even as the last tab of
/// its dock (where the dock keeps any other panel).
fn is_program(panel: &std::sync::Arc<dyn BasePanelView>) -> bool {
    panel
        .view()
        .downcast::<crate::program_panel::ProgramPanel>()
        .is_ok()
}

/// Closes a panel from its tab (close button, middle click): through the
/// workspace of its window. Not for use while that workspace updates.
pub fn close(panel: PanelId, window: &mut Window, cx: &mut App) {
    if let Some((_, workspace)) = crate::workspaces::by_id(crate::workspaces::id(window), cx) {
        workspace.update(cx, |workspace, cx| workspace.close_panel(panel, window, cx));
    }
}

impl Workspace {
    /// Closes a panel as its tab's or title bar's close button does: a
    /// program's last view still asks about unsaved changes, then the window
    /// shows the welcome screen.
    pub(crate) fn close_panel(
        &mut self,
        panel: PanelId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let group = cx
            .try_global::<Tabs>()
            .and_then(|tabs| tabs.groups.get(&panel).cloned());
        let Some(group) = group else {
            return;
        };
        // A project's last view asks about its unsaved changes first.
        self.close_view_asking(panel, window, cx, move |this, window, cx| {
            if group.is_panel_closable(panel, cx) {
                group.close(panel, window, cx);
                return;
            }
            // A dock's last panel, which its group keeps: closed as its
            // title bar's close button does. A program view's unsaved edits
            // are settled first.
            let program = group
                .panels()
                .iter()
                .any(|candidate| candidate.panel_id(cx) == panel && is_program(candidate));
            if program && !crate::panel_hub::allow_discarding_views(window, cx) {
                return;
            }
            // Its own window's dock: a detached one's, perhaps.
            let dock = this
                .dock_holding(panel, cx)
                .map_or_else(|| this.dock.clone(), |(_, dock)| dock);
            dock.update(cx, |dock, cx| {
                crate::dock_skin::close_sole_panel(dock, panel, window, cx)
            });
            this.save(cx);
        });
    }

    /// Names the active program's project in the window title ("libfoo ›
    /// util.o • — Kirin"), as tabs of a multi-file project show only the file.
    pub(crate) fn update_window_title(&mut self, window: &mut Window, cx: &App) {
        let hub = crate::panel_hub::hub(cx).read(cx);
        let title = hub
            .sources
            .last_active
            .get(&crate::workspaces::id(window))
            .and_then(|id| hub.contexts.get(id))
            .and_then(|context| {
                let project = hub.knowledge.get(&context.program.image)?;
                let mut title = project.title();
                if project.images.len() > 1 {
                    title = format!("{title} › {}", context.program.name);
                }
                if project.modified() {
                    title.push_str(" •");
                }
                Some(format!("{title} — Kirin"))
            })
            .unwrap_or_else(|| "Kirin".into());
        if title != self.window_title {
            window.set_window_title(&title);
            self.window_title = title;
        }
    }

    /// Runs a tab command; returns whether `id` was one.
    pub(crate) fn tab_command(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let step = match id {
            "kirin.next-tab" => Some(1isize),
            "kirin.previous-tab" => Some(-1),
            _ => None,
        };
        if let Some(step) = step {
            if let Some(group) = current_group(window, cx) {
                let shown = visible(&group, cx);
                if let Some(at) = shown.iter().position(|ix| *ix == group.active_ix()) {
                    let next = (at as isize + step).rem_euclid(shown.len() as isize) as usize;
                    activate(&group, shown[next], window, cx);
                }
            }
            return true;
        }
        if let Some(n) = id
            .strip_prefix("kirin.tab-")
            .and_then(|n| n.parse::<usize>().ok())
        {
            if let Some(group) = current_group(window, cx) {
                let shown = visible(&group, cx);
                // The last position always means the last tab, as in browsers.
                let at = if n >= 9 {
                    shown.len().checked_sub(1)
                } else {
                    Some(n - 1)
                };
                if let Some(&ix) = at.and_then(|at| shown.get(at)) {
                    activate(&group, ix, window, cx);
                }
            }
            return true;
        }
        match id {
            "kirin.close-tab" => {
                // The focused panel, else the program views' active tab. A
                // program view closes as from its tab: its project's last
                // view asks about unsaved changes.
                if let Some(panel) = command_panel(window, cx) {
                    self.close_panel(panel, window, cx);
                }
                true
            }
            _ => false,
        }
    }
}
