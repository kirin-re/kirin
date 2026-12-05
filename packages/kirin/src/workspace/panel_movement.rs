//! Implements the Move panel… dialog, which moves a panel between dock groups without
//! dragging.

use super::*;
use gpui_kit::component::{
    IndexPath, Placement, WindowExt,
    dock::{InsertTarget, PanelId},
    select::{SearchableVec, Select, SelectState},
};
type Picker = Entity<SelectState<SearchableVec<String>>>;
struct Entry {
    id: PanelId,
    label: String,
}
#[derive(Clone, Copy)]
enum Destination {
    Panel(PanelId),
    EmptyArea(DockPlacement),
}
struct MoveForm {
    workspace: WeakEntity<Workspace>,
    panels: Vec<Entry>,
    targets: Vec<Destination>,
    source: Picker,
    destination: Picker,
    position: Picker,
    error: Option<String>,
}
const PLACEMENTS: [DockPlacement; 4] = [
    DockPlacement::Center,
    DockPlacement::Left,
    DockPlacement::Right,
    DockPlacement::Bottom,
];
impl Workspace {
    /// Returns the number of panels in the dock of this main window.
    pub(super) fn movable_panel_count(&self, cx: &App) -> usize {
        PLACEMENTS
            .iter()
            .filter_map(|&p| self.dock.read(cx).layout(p))
            .map(|t| t.panels().count())
            .sum()
    }

    /// Opens the Move panel… dialog with the focused panel preselected as the source.
    pub(super) fn open_panel_movement(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut panels = Vec::new();
        let mut focused = 0;

        for placement in PLACEMENTS {
            let dock = self.dock.read(cx);
            let Some(tree) = dock.layout(placement) else {
                continue;
            };

            for id in tree.panels() {
                let Some(panel) = dock.panel(id) else {
                    continue;
                };
                let state = panel.dump(cx);
                let value = match &state.info {
                    PanelInfo::Panel(value) => value,
                    _ => continue,
                };
                let title = match state.panel_name.as_str() {
                    "kirin.program" => value["id"]
                        .as_u64()
                        .and_then(|id| {
                            panel_hub::hub(cx)
                                .read(cx)
                                .contexts
                                .get(&id)
                                .map(|c| c.program.name.clone())
                        })
                        .unwrap_or_else(|| "Program".into()),
                    "kirin.companion" => {
                        if value["role"] == "inventory" {
                            "Inventory".into()
                        } else {
                            "Context".into()
                        }
                    }
                    "kirin.decompiler" => "Decompiler".into(),
                    "kirin.welcome" => "Welcome".into(),
                    _ => value["title"]
                        .as_str()
                        .unwrap_or(&state.panel_name)
                        .to_owned(),
                };

                if panel.focus_handle(cx).contains_focused(window, cx) {
                    focused = panels.len();
                }
                let area = match placement {
                    DockPlacement::Center => "Center",
                    DockPlacement::Left => "Left",
                    DockPlacement::Right => "Right",
                    DockPlacement::Bottom => "Bottom",
                };
                panels.push(Entry {
                    id,
                    label: format!("{area} · {title}"),
                });
            }
        }
        if panels.is_empty() {
            crate::widgets::alerts::toast(
                window,
                crate::widgets::alerts::Tone::Info,
                "Open a panel before moving it.",
                cx,
            );
            return;
        }
        let mut counts = std::collections::BTreeMap::new();

        for panel in &panels {
            *counts.entry(panel.label.clone()).or_insert(0) += 1;
        }
        let mut seen = std::collections::BTreeMap::new();

        for panel in &mut panels {
            if counts[&panel.label] > 1 {
                let ordinal = seen.entry(panel.label.clone()).or_insert(0);
                *ordinal += 1;
                panel.label = format!("{} ({ordinal})", panel.label);
            }
        }
        let labels: Vec<_> = panels.iter().map(|p| p.label.clone()).collect();
        let source = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(labels.clone()),
                Some(IndexPath::new(focused)),
                window,
                cx,
            )
        });
        let mut targets: Vec<_> = panels.iter().map(|p| Destination::Panel(p.id)).collect();
        let mut target_labels = labels;

        for area in PLACEMENTS {
            if self
                .dock
                .read(cx)
                .layout(area)
                .is_none_or(|tree| tree.panels().next().is_none())
            {
                targets.push(Destination::EmptyArea(area));
                target_labels.push(format!(
                    "{} (empty)",
                    match area {
                        DockPlacement::Center => "Center workspace",
                        DockPlacement::Left => "Left sidebar",
                        DockPlacement::Right => "Right sidebar",
                        DockPlacement::Bottom => "Bottom dock",
                    }
                ));
            }
        }
        let destination = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(target_labels),
                Some(IndexPath::new(if focused == 0 { 1 } else { 0 })),
                window,
                cx,
            )
        });
        let position = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(
                    [
                        "Join tab group",
                        "Split left",
                        "Split right",
                        "Split above",
                        "Split below",
                    ]
                    .map(str::to_owned)
                    .to_vec(),
                ),
                Some(IndexPath::new(0)),
                window,
                cx,
            )
        });
        let workspace = cx.weak_entity();
        let form = cx.new(|_| MoveForm {
            workspace,
            panels,
            targets,
            source,
            destination,
            position,
            error: None,
        });
        let initial_focus = std::cell::Cell::new(true);
        window.open_dialog(cx, move |dialog, window, cx| {
            if initial_focus.replace(false) {
                form.read(cx).source.focus_handle(cx).focus(window, cx);
            }
            let save = form.clone();
            let button = form.clone();
            dialog
                .title("Move panel")
                .overlay_closable(false)
                .on_ok(move |_, window, cx| {
                    save.update(cx, |f, cx| f.apply(window, cx));
                    false
                })
                .child(form.clone())
                .footer(
                    div()
                        .flex()
                        .gap_2()
                        .child(Button::new("move-panel-apply").label("Move").on_click(
                            move |_, window, cx| button.update(cx, |f, cx| f.apply(window, cx)),
                        ))
                        .child(
                            Button::new("move-panel-cancel")
                                .ghost()
                                .label("Cancel")
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        ),
                )
        });
    }
}
impl MoveForm {
    fn apply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let selections = [&self.source, &self.destination, &self.position]
            .map(|s| s.read(cx).selected_index(cx).map(|i| i.row));
        let [Some(source), Some(destination), Some(position)] = selections else {
            return;
        };
        let (Some(source), Some(destination)) =
            (self.panels.get(source), self.targets.get(destination))
        else {
            return;
        };

        if matches!(destination, Destination::Panel(id) if source.id == *id) {
            self.error = Some("Choose a different destination panel.".into());
            cx.notify();
            return;
        }
        let source = source.id;
        let destination = *destination;
        let result = self.workspace.update(cx, |workspace, cx| {
            let dock = workspace.dock.read(cx);
            let panel = dock
                .panel(source)
                .cloned()
                .ok_or("The source panel has closed. Reopen Move panel.")?;
            let (area, target) = match destination {
                Destination::Panel(destination) => {
                    let (area, node) = PLACEMENTS
                        .iter()
                        .find_map(|&area| {
                            dock.layout(area)
                                .and_then(|t| t.find_panel_node(destination))
                                .map(|n| (area, n))
                        })
                        .ok_or("The destination has closed. Reopen Move panel.")?;
                    let target = match position {
                        0 => InsertTarget::Tabs {
                            node,
                            ix: None,
                            activate: true,
                        },
                        1..=4 => InsertTarget::Split {
                            node,
                            placement: [
                                Placement::Left,
                                Placement::Right,
                                Placement::Top,
                                Placement::Bottom,
                            ][position - 1],
                            size: None,
                        },
                        _ => return Err("Choose a placement."),
                    };
                    (area, target)
                }
                Destination::EmptyArea(area) => {
                    if position != 0 {
                        return Err("Choose Join tab group when moving into an empty area.");
                    }
                    if dock
                        .layout(area)
                        .is_some_and(|tree| tree.panels().next().is_some())
                    {
                        return Err("The destination is no longer empty. Reopen Move panel.");
                    }
                    workspace.dock.update(cx, |dock, cx| {
                        if !dock.has_dock(area) && area != DockPlacement::Center {
                            dock.set_dock(area, DockLayout::tabs(), window, cx);
                        }
                    });
                    let node = workspace
                        .dock
                        .read(cx)
                        .layout(area)
                        .ok_or("Destination unavailable.")?
                        .root()
                        .id();
                    (
                        area,
                        InsertTarget::Split {
                            node,
                            placement: Placement::Right,
                            size: None,
                        },
                    )
                }
            };
            workspace.dock.update(cx, |dock, cx| {
                dock.set_zoomed_out(window, cx);
                dock.move_panel(source, target, window, cx);

                if area != DockPlacement::Center && !dock.is_dock_open(area) {
                    dock.toggle_dock(area, window, cx);
                }
                dock.select_panel(source, window, cx);
            });

            if let Some(slot) = super::layout::auto_slot(area) {
                workspace.auto_collapsed[slot] = false;
            }
            workspace.save(cx);
            cx.notify();
            Ok(panel.focus_handle(cx))
        });

        match result {
            Ok(Ok(focus)) => {
                window.close_dialog(cx);
                focus.focus(window, cx);
            }
            Ok(Err(error)) => {
                self.error = Some(error.into());
                cx.notify();
            }
            Err(_) => window.close_dialog(cx),
        }
    }
}
impl Render for MoveForm {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap_1()
            .text_sm()
            .child("Panel to move")
            .child(
                Select::new(&self.source)
                    .small()
                    .accessibility_label("Panel to move")
                    .w_full(),
            )
            .child("Destination")
            .child(
                Select::new(&self.destination)
                    .small()
                    .accessibility_label("Destination")
                    .w_full(),
            )
            .child("Placement")
            .child(
                Select::new(&self.position)
                    .small()
                    .accessibility_label("Placement")
                    .w_full(),
            )
            .children(self.error.clone())
    }
}
