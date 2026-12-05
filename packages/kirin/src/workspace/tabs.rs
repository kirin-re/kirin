//! Handles tab navigation and closing.
//!
//! This covers switching tabs from the keyboard (in bar order or by position), closing tabs
//! with a key or a middle click, and the recency order that the tab search lists them in.
//!
//! The dock tells only its tab bar renderer which group holds a panel. The dock skin
//! therefore records each group as its bar renders (`record`), and the commands here act
//! on those records.

use super::Workspace;
use gpui_kit::{component::dock::*, *};
use std::collections::HashMap;

/// Tab group state recorded by the tab bar renderer, kept as a global.
#[derive(Default)]
struct Tabs {
    /// Group holding each panel, as last rendered.
    groups: HashMap<PanelId, TabGroupContext>,

    /// Active panel of each group, as last rendered.
    active: HashMap<NodeId, PanelId>,

    /// Panels alone in their group, whose header shows a title instead of tabs.
    alone: std::collections::HashSet<PanelId>,

    /// Panels whose tab may be closed, as last rendered.
    closable: std::collections::HashSet<PanelId>,

    /// Panels by when they were last active, most recent first.
    recent: Vec<PanelId>,

    /// Tab search built for the active panel of a group, until its title suffix takes it.
    ///
    /// See `stash_search`.
    search: Option<(PanelId, AnyElement)>,
}
impl Global for Tabs {}

/// Returns the tab text of a panel, as listed in the tab search of its group.
pub fn label(panel: &std::sync::Arc<dyn BasePanelView>, cx: &App) -> SharedString {
    let view = panel.view();

    if let Ok(program) = view
        .clone()
        .downcast::<crate::panels::program::ProgramPanel>()
    {
        return program.read(cx).tab_label(cx).0.into();
    }
    if let Ok(companion) = view
        .clone()
        .downcast::<crate::panels::companion::CompanionPanel>()
    {
        return companion.read(cx).tab_label().into();
    }
    if let Ok(decompiler) = view
        .clone()
        .downcast::<crate::panels::decompiler::DecompilerPanel>()
    {
        return decompiler.read(cx).tab_label().into();
    }
    if let Ok(unavailable) = view
        .clone()
        .downcast::<crate::panels::placeholder::UnavailablePanel>()
    {
        return unavailable.read(cx).tab_label().into();
    }
    if view
        .downcast::<crate::panels::welcome::WelcomePanel>()
        .is_ok()
    {
        return "Welcome".into();
    }
    panel.panel_name(cx).into()
}

/// Returns the detail line shown under a tab name in the tab search.
///
/// For a file in a multi-file project, the detail names the project. For a single-file
/// project, it names the file when the project title differs from the file name.
pub fn detail(panel: &std::sync::Arc<dyn BasePanelView>, cx: &App) -> Option<SharedString> {
    let program = panel
        .view()
        .downcast::<crate::panels::program::ProgramPanel>()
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

/// Builds the tab search for the active panel of `group` and stashes it for `take_search`.
///
/// The title suffix of that panel shows the search left of the group controls. The search
/// is built here, before the dock renders the suffix, because the dock renders it while
/// updating the panel and the search reads every panel of the group.
pub fn stash_search(group: &TabGroupContext, window: &mut Window, cx: &mut App) {
    let search = (visible(group, cx).len() >= 2 && !group.is_collapsed())
        .then(|| group.active_panel().map(|panel| panel.panel_id(cx)))
        .flatten()
        .map(|panel| (panel, super::tab_search::button(group, window, cx)));
    cx.default_global::<Tabs>().search = search;
}

/// Takes the tab search stashed for `panel`, if any. A stashed search is returned once.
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

/// Returns the panels ordered by when they were last active, most recent first.
pub fn recent(cx: &App) -> Vec<PanelId> {
    cx.try_global::<Tabs>()
        .map(|tabs| tabs.recent.clone())
        .unwrap_or_default()
}

/// Records the group that a tab bar is drawing, its active tab, and which tabs may close.
pub fn record(group: &TabGroupContext, cx: &mut App) {
    cx.default_global::<Tabs>();
    let ids: Vec<PanelId> = group.panels().iter().map(|p| p.panel_id(cx)).collect();
    let active = group.active_panel().map(|p| p.panel_id(cx));

    // Closability is read here and not while a tab title renders, because the dock renders
    // a title while updating its panel, and closability may read that panel. A group with
    // one visible panel shows a header instead of tabs. Its title keeps its own close
    // button, over the unsaved dot, beside the close button of the header.
    let alone = group.panels().iter().filter(|p| p.visible(cx)).count() == 1;
    let closable: Vec<bool> = group
        .panels()
        .iter()
        .zip(&ids)
        .map(|(panel, id)| {
            !group.is_collapsed() && (group.is_panel_closable(*id, cx) || is_program(panel))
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

/// Returns `(active, closable)` for the tab of `panel`, as its tab bar last recorded.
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

/// Returns `true` if `panel` was alone in its group when last rendered.
pub fn alone(panel: EntityId, cx: &App) -> bool {
    cx.try_global::<Tabs>()
        .is_some_and(|tabs| tabs.alone.contains(&PanelId::from(panel)))
}

/// Returns the focused panel and its group.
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

/// Returns the group that tab commands act on.
///
/// This is the group of the focused panel, or otherwise the group of the active program view.
fn current_group(window: &Window, cx: &App) -> Option<TabGroupContext> {
    if let Some((_, group)) = focused_group(window, cx) {
        return Some(group);
    }
    let tabs = cx.try_global::<Tabs>()?;
    let hub = crate::panel_hub::hub(cx).read(cx);
    let view = hub
        .sources
        .last_active
        .get(&super::workspaces::id(window))
        .and_then(|id| hub.views.get(id))
        .and_then(|view| view.upgrade())?;
    tabs.groups.get(&PanelId::from(view.entity_id())).cloned()
}

/// Returns the panel that a window command acts on.
///
/// This is the focused panel, or otherwise the active tab in the group of the active
/// program view.
pub(crate) fn command_panel(window: &Window, cx: &App) -> Option<PanelId> {
    focused_group(window, cx)
        .map(|(panel, _)| panel)
        .or_else(|| {
            current_group(window, cx).and_then(|group| Some(group.active_panel()?.panel_id(cx)))
        })
}

/// Returns the indices of the visible tabs in `group`.
fn visible(group: &TabGroupContext, cx: &App) -> Vec<usize> {
    group
        .panels()
        .iter()
        .enumerate()
        .filter(|(_, p)| p.visible(cx))
        .map(|(ix, _)| ix)
        .collect()
}

/// Activates and focuses the tab at `ix` in `group`.
pub fn activate(group: &TabGroupContext, ix: usize, window: &mut Window, cx: &mut App) {
    let Some(panel) = group.panels().get(ix).cloned() else {
        return;
    };
    group.select_tab(ix, window, cx);
    let focus = panel.focus_handle(cx);
    window.focus(&focus, cx);
}

/// Returns `true` if `panel` is a program view.
///
/// Program views can close even as the last tab of their dock, where the dock keeps any
/// other panel.
fn is_program(panel: &std::sync::Arc<dyn BasePanelView>) -> bool {
    panel
        .view()
        .downcast::<crate::panels::program::ProgramPanel>()
        .is_ok()
}

/// Closes a panel from its tab, through the workspace of its window.
///
/// Used by the close button and middle click.
///
/// # Panics
///
/// Panics if called while that workspace is being updated.
pub fn close(panel: PanelId, window: &mut Window, cx: &mut App) {
    if let Some((_, workspace)) = super::workspaces::by_id(super::workspaces::id(window), cx) {
        workspace.update(cx, |workspace, cx| workspace.close_panel(panel, window, cx));
    }
}

impl Workspace {
    /// Closes a panel like the close button on its tab or header.
    ///
    /// Closing the last view of a project asks about unsaved changes first.
    pub(super) fn close_panel(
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

        // Closing the last view of a project asks about its unsaved changes first.
        self.close_view_asking(panel, window, cx, move |this, window, cx| {
            if group.is_panel_closable(panel, cx) {
                group.close(panel, window, cx);
                return;
            }

            // The group keeps the last panel of a dock, so it is closed the same way as by the
            // header close button. Unsaved edits in a program view are settled first.
            let program = group
                .panels()
                .iter()
                .any(|candidate| candidate.panel_id(cx) == panel && is_program(candidate));
            if program && !crate::panel_hub::allow_discarding_views(window, cx) {
                return;
            }

            // The panel may be in the dock of a detached window.
            let dock = this
                .dock_holding(panel, cx)
                .map_or_else(|| this.dock.clone(), |(_, dock)| dock);
            dock.update(cx, |dock, cx| {
                super::dock_skin::close_sole_panel(dock, panel, window, cx)
            });
            this.save(cx);
        });
    }

    /// Sets the window title to the project of the active program, as "libfoo › util.o • — Kirin".
    ///
    /// The title names the file too in a multi-file project, because its tabs show only the
    /// file.
    pub(super) fn update_window_title(&mut self, window: &mut Window, cx: &App) {
        let hub = crate::panel_hub::hub(cx).read(cx);
        let title = hub
            .sources
            .last_active
            .get(&super::workspaces::id(window))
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

    /// Runs the tab command `id` and returns `true` if `id` is a tab command.
    pub(super) fn tab_command(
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

                // Tab 9 always selects the last tab, as in browsers.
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
                // Closing a program view behaves like its tab close button, so closing the last
                // view of a project asks about unsaved changes.
                if let Some(panel) = command_panel(window, cx) {
                    self.close_panel(panel, window, cx);
                }
                true
            }
            _ => false,
        }
    }
}
