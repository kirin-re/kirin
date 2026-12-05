//! Resets dock layouts while keeping existing panel instances alive.

use super::*;
use gpui_kit::component::dock::InsertTarget;

impl Workspace {
    pub(super) fn reset_layout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let active_source = panel_hub::hub(cx)
            .read(cx)
            .sources
            .last_active
            .get(&self.window_id)
            .copied();
        let mut groups = [Vec::new(), Vec::new(), Vec::new()];
        let mut active_program = None;
        let mut has_context = false;
        let mut decompiler = None;
        {
            let dock = self.dock.read(cx);

            for placement in [
                DockPlacement::Center,
                DockPlacement::Left,
                DockPlacement::Right,
                DockPlacement::Bottom,
            ] {
                if let Some(tree) = dock.layout(placement) {
                    for id in tree.panels() {
                        let Some(panel) = dock.panel(id) else {
                            continue;
                        };
                        let state = panel.dump(cx);
                        let data = match &state.info {
                            PanelInfo::Panel(value) => Some(value),
                            _ => None,
                        };
                        let role = data.and_then(|value| value["role"].as_str());
                        let group = match (state.panel_name.as_str(), role) {
                            ("kirin.companion", Some("inventory")) => 1,
                            ("kirin.companion", _) => {
                                has_context = true;
                                2
                            }
                            ("kirin.decompiler", _) => {
                                decompiler.get_or_insert(id);
                                2
                            }
                            _ => 0,
                        };

                        if state.panel_name == "kirin.program"
                            && data.and_then(|value| value["id"].as_u64()) == active_source
                        {
                            active_program = Some(id);
                        }
                        groups[group].push(id);
                    }
                }
            }
        }

        // The decompiler leads its group, wherever it was.
        if let Some(id) = decompiler
            && let Some(at) = groups[2].iter().position(|&panel| panel == id)
        {
            let id = groups[2].remove(at);
            groups[2].insert(0, id);
        }

        // Only missing default roles get new panels, so existing filters and bindings survive.
        if groups[1].is_empty() {
            let panel =
                panel_handle(cx.new(|cx| CompanionPanel::new(Companion::Inventory, window, cx)));
            let id = panel.panel_id(cx);
            self.dock.update(cx, |dock, cx| {
                dock.add_panel_view(panel, DockPlacement::Left, None, window, cx)
            });
            groups[1].push(id);
        }
        if !has_context {
            let panel =
                panel_handle(cx.new(|cx| CompanionPanel::new(Companion::Context, window, cx)));
            let id = panel.panel_id(cx);
            self.dock.update(cx, |dock, cx| {
                dock.add_panel_view(panel, DockPlacement::Right, None, window, cx)
            });
            groups[2].push(id);
        }
        if decompiler.is_none() {
            let panel = panel_handle(cx.new(|cx| {
                decompiler::DecompilerPanel::new(
                    kirin_app::navigation::Binding::FollowActive,
                    window,
                    cx,
                )
            }));
            let id = panel.panel_id(cx);
            self.dock.update(cx, |dock, cx| {
                dock.add_panel_view(panel, DockPlacement::Right, None, window, cx)
            });
            groups[2].insert(0, id);
            decompiler = Some(id);
        }
        if groups[0].is_empty() {
            let panel = panel_handle(cx.new(|cx| welcome::WelcomePanel::new(None, cx)));
            let id = panel.panel_id(cx);
            self.dock.update(cx, |dock, cx| {
                dock.add_panel_view(panel, DockPlacement::Center, None, window, cx)
            });
            groups[0].push(id);
        }
        self.dock.update(cx, |dock, cx| {
            dock.set_zoomed_out(window, cx);

            for (placement, panels) in [
                DockPlacement::Center,
                DockPlacement::Left,
                DockPlacement::Right,
            ]
            .into_iter()
            .zip(groups)
            {
                if dock.layout(placement).is_none() {
                    dock.set_dock(placement, DockLayout::tabs(), window, cx);
                }
                let anchor = panels[0];

                if dock
                    .layout(placement)
                    .and_then(|tree| tree.find_panel_node(anchor))
                    .is_none()
                {
                    let root = dock.layout(placement).unwrap().root().id();
                    dock.move_panel(
                        anchor,
                        InsertTarget::Split {
                            node: root,
                            placement: gpui_kit::component::Placement::Right,
                            size: None,
                        },
                        window,
                        cx,
                    );
                }
                for panel in panels.into_iter().skip(1) {
                    let node = dock
                        .layout(placement)
                        .unwrap()
                        .find_panel_node(anchor)
                        .unwrap();
                    dock.move_panel(
                        panel,
                        InsertTarget::Tabs {
                            node,
                            ix: None,
                            activate: false,
                        },
                        window,
                        cx,
                    );
                }
            }
            dock.remove_dock(DockPlacement::Bottom, window, cx);

            for (placement, width) in [(DockPlacement::Left, 240.), (DockPlacement::Right, 400.)] {
                dock.set_dock_size(placement, px(width), window, cx);

                if !dock.is_dock_open(placement) {
                    dock.toggle_dock(placement, window, cx);
                }
            }
            if let Some(program) = active_program {
                dock.select_panel(program, window, cx);
            }
            if let Some(decompiler) = decompiler {
                dock.select_panel(decompiler, window, cx);
            }
        });
        self.compact_level = 255;
        self.auto_collapsed = [false; 2];
        self.save(cx);
        cx.notify();
    }
}

type LivePanel = std::sync::Arc<dyn gpui_kit::component::dock::BasePanelView>;

/// Live panels waiting to be placed by a layout restore, keyed by panel identity.
///
/// The global is installed only while `restore_previous_layout` loads a layout
/// synchronously. The dock renderer takes panels from it through `reuse_panel` instead of
/// rebuilding a panel from its saved payload.
#[derive(Default)]
struct ReusedPanels(
    std::cell::RefCell<std::collections::BTreeMap<PanelKey, std::collections::VecDeque<LivePanel>>>,
);
impl Global for ReusedPanels {}

/// Identity of a saved panel, used to match it with a live panel.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum PanelKey {
    /// Panel name and the `id` field of its saved payload.
    Identified(String, u64),

    /// Whole serialized state of a panel whose payload has no `id`.
    ///
    /// Unavailable plugins own their payload schema, so Kirin must not inject an id into it.
    Opaque(String),
}

fn panel_key(state: &PanelState) -> Option<PanelKey> {
    match &state.info {
        PanelInfo::Panel(value) => Some(match value["id"].as_u64() {
            Some(id) => PanelKey::Identified(state.panel_name.clone(), id),
            None => {
                PanelKey::Opaque(serde_json::to_string(state).expect("serializable panel state"))
            }
        }),
        _ => None,
    }
}

/// Returns a live panel matching the saved `state` while a layout restore is in progress.
pub(crate) fn reuse_panel(state: &PanelState, cx: &App) -> Option<LivePanel> {
    cx.try_global::<ReusedPanels>()?
        .0
        .borrow_mut()
        .get_mut(&panel_key(state)?)?
        .pop_front()
}

/// Removes panels from a saved layout that have no live counterpart in `open`.
///
/// `restored` counts the panels kept so far for each key, so duplicate instances are kept
/// only as often as they are open. Empty groups are dropped, and the active tab and split
/// sizes follow the kept children.
fn retain_open_panels(
    mut state: PanelState,
    open: &std::collections::BTreeMap<PanelKey, usize>,
    restored: &mut std::collections::BTreeMap<PanelKey, usize>,
) -> Option<PanelState> {
    if let Some(key) = panel_key(&state) {
        let count = restored.get(&key).copied().unwrap_or_default();
        let limit = open.get(&key).copied().unwrap_or_default();

        if count >= limit {
            return None;
        }
        restored.insert(key, count + 1);
        return Some(state);
    }
    let mut kept = Vec::new();
    let children: Vec<_> = state
        .children
        .into_iter()
        .enumerate()
        .filter_map(|(index, child)| {
            retain_open_panels(child, open, restored).inspect(|_| {
                kept.push(index);
            })
        })
        .collect();
    if children.is_empty() {
        return None;
    }
    match &mut state.info {
        PanelInfo::Tabs { active_index } => {
            *active_index = kept
                .iter()
                .position(|index| index == active_index)
                .unwrap_or(0)
        }
        PanelInfo::Stack { sizes, .. } => {
            *sizes = kept
                .iter()
                .map(|&i| sizes.get(i).copied().unwrap_or(px(0.)))
                .collect()
        }
        _ => {}
    }
    state.children = children;
    Some(state)
}

/// Returns the width of a newly created sidebar, matching the default layout.
pub(crate) fn sidebar_width(placement: DockPlacement) -> Pixels {
    match placement {
        DockPlacement::Left => px(240.),
        _ => px(400.),
    }
}

/// Returns the index in `Workspace::auto_collapsed` for a sidebar placement.
pub(crate) fn auto_slot(placement: DockPlacement) -> Option<usize> {
    match placement {
        DockPlacement::Right => Some(0),
        DockPlacement::Left => Some(1),
        _ => None,
    }
}

impl Workspace {
    /// Opens `panel` in the sidebar at `placement` and shows it.
    ///
    /// A sidebar that was removed when its last panel closed comes back at its default width.
    /// A collapsed sidebar opens, so its collapse button returns with it.
    pub(super) fn open_in_sidebar(
        &mut self,
        panel: std::sync::Arc<dyn gpui_kit::component::dock::BasePanelView>,
        placement: DockPlacement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = panel.panel_id(cx);
        self.dock.update(cx, |dock, cx| {
            let size = (!dock.has_dock(placement)).then(|| sidebar_width(placement));
            dock.add_panel_view(panel, placement, size, window, cx);
            if !dock.is_dock_open(placement) {
                dock.toggle_dock(placement, window, cx);
            }
            dock.select_panel(id, window, cx);
        });
        if let Some(slot) = auto_slot(placement) {
            self.auto_collapsed[slot] = false;
        }
        self.save(cx);
    }

    /// Restores the layout saved before the last reset, keeping the live panel instances.
    ///
    /// Panels closed since the reset are left out, and panels opened since then are added in
    /// a tab group beside the center.
    pub(super) fn restore_previous_layout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut previous) = self.previous.clone() else {
            return;
        };
        let reused = ReusedPanels::default();
        let mut current = Vec::new();
        {
            let dock = self.dock.read(cx);

            for placement in [
                DockPlacement::Center,
                DockPlacement::Left,
                DockPlacement::Right,
                DockPlacement::Bottom,
            ] {
                if let Some(tree) = dock.layout(placement) {
                    for id in tree.panels() {
                        if let Some(panel) = dock.panel(id) {
                            let state = panel.dump(cx);

                            if let Some(key) = panel_key(&state) {
                                reused
                                    .0
                                    .borrow_mut()
                                    .entry(key)
                                    .or_default()
                                    .push_back(panel.clone());
                                current.push(state);
                            }
                        }
                    }
                }
            }
        }
        let open = reused
            .0
            .borrow()
            .iter()
            .map(|(key, panels)| (key.clone(), panels.len()))
            .collect();
        let mut restored = std::collections::BTreeMap::new();
        let mut center = retain_open_panels(previous.center, &open, &mut restored);

        for dock in [
            &mut previous.left_dock,
            &mut previous.right_dock,
            &mut previous.bottom_dock,
        ] {
            *dock = dock.take().and_then(|old| {
                retain_open_panels(old.panel().clone(), &open, &mut restored).map(|panel| {
                    gpui_kit::component::dock::DockState::new(
                        panel,
                        old.placement(),
                        old.size(),
                        old.open(),
                    )
                })
            });
        }
        let mut remaining = restored.clone();
        let added: Vec<_> = current
            .into_iter()
            .filter(|panel| {
                let Some(key) = panel_key(panel) else {
                    return true;
                };
                let count = remaining.entry(key).or_default();

                if *count == 0 {
                    true
                } else {
                    *count -= 1;
                    false
                }
            })
            .collect();
        if !added.is_empty() {
            let mut tabs = PanelState::new("TabPanel");
            tabs.info = PanelInfo::tabs(0);
            tabs.children = added;
            center = Some(match center {
                Some(old) => {
                    let mut split = PanelState::new("StackPanel");
                    split.info = PanelInfo::stack(vec![px(0.), px(0.)], Axis::Horizontal);
                    split.children = vec![old, tabs];
                    split
                }
                None => tabs,
            });
        }
        previous.center = center.unwrap_or_else(|| {
            let mut tabs = PanelState::new("TabPanel");
            tabs.info = PanelInfo::tabs(0);
            tabs
        });
        let identities: Vec<_> = reused
            .0
            .borrow()
            .values()
            .flatten()
            .map(|panel| panel.panel_id(cx))
            .collect();
        cx.set_global(reused);
        let result = self
            .dock
            .update(cx, |dock, cx| dock.load(previous, window, cx));
        cx.remove_global::<ReusedPanels>();

        match result {
            Ok(()) => {
                debug_assert!(
                    identities
                        .iter()
                        .all(|id| self.dock.read(cx).panel(*id).is_some())
                );
                self.previous = None;
                self.compact_level = 255;
                self.auto_collapsed = [false; 2];
                self.save(cx);
            }
            Err(error) => crate::widgets::alerts::toast(
                window,
                crate::widgets::alerts::Tone::Error,
                format!("Could not restore the previous layout: {error}"),
                cx,
            ),
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[core::prelude::v1::test]
    fn opaque_placeholder_payloads_and_duplicate_instances_survive_arrangement_restore() {
        let mut unknown = PanelState::new("vendor.findings");
        unknown.info = PanelInfo::panel(serde_json::json!({"schema":3,"opaque":{"rows":[1,2,3]}}));
        let key = panel_key(&unknown).unwrap();
        let mut tabs = PanelState::new("TabPanel");
        tabs.info = PanelInfo::tabs(1);
        tabs.children = vec![unknown.clone(), unknown.clone()];
        let open = std::collections::BTreeMap::from([(key.clone(), 2)]);
        let mut restored = std::collections::BTreeMap::new();
        let result = retain_open_panels(tabs.clone(), &open, &mut restored).unwrap();
        assert_eq!(result, tabs);
        assert_eq!(restored, open);
        let mut restored = std::collections::BTreeMap::new();
        let result = retain_open_panels(
            tabs,
            &std::collections::BTreeMap::from([(key, 1)]),
            &mut restored,
        )
        .unwrap();
        assert_eq!(result.children, vec![unknown]);
        assert_eq!(result.info, PanelInfo::tabs(0));
    }
    #[core::prelude::v1::test]
    fn arrangement_restore_omits_closed_panels_and_preserves_active_tab_and_sizes() {
        let panel = |id| {
            let mut state = PanelState::new("kirin.program");
            state.info = PanelInfo::panel(serde_json::json!({"id": id}));
            state
        };
        let mut tabs = PanelState::new("TabPanel");
        tabs.info = PanelInfo::tabs(1);
        tabs.children = vec![panel(1), panel(2), panel(2)];
        let mut split = PanelState::new("StackPanel");
        split.info = PanelInfo::stack(vec![px(100.), px(500.)], Axis::Horizontal);
        split.children = vec![panel(1), tabs];
        let open = std::collections::BTreeMap::from([(
            PanelKey::Identified("kirin.program".into(), 2),
            1,
        )]);
        let mut restored = std::collections::BTreeMap::new();
        let result = retain_open_panels(split, &open, &mut restored).unwrap();
        assert_eq!(
            result.info,
            PanelInfo::stack(vec![px(500.)], Axis::Horizontal)
        );
        assert_eq!(result.children.len(), 1);
        assert_eq!(result.children[0].info, PanelInfo::tabs(0));
        assert_eq!(result.children[0].children, vec![panel(2)]);
        assert_eq!(restored, open);
    }
}
