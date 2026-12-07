//! One tab of a group's tab bar.

use zgui::prelude::*;
use zgui::{component, view};
use zgui_ui::prelude::*;

use crate::PanelId;
use crate::model::tree::NodeId;
use crate::view::area::{Area, Refs, flag};
use crate::view::close_slot::CloseSlotProps;
use crate::view::drag::{DRAG_START, Phase};
use crate::view::group_menu::PanelMenuProps;
use crate::view::tab_title::TabTitleProps;

/// Shows one tab of `group` for `panel`.
///
/// A press shows the panel and focuses it. Dragging moves the tab (see `drag.rs`). A middle click
/// anywhere on the tab asks to close it, and a right click opens the panel's menu. The arrow keys,
/// Home and End move along the bar.
#[component]
pub fn DockTab(area: Area, group: NodeId, panel: PanelId) -> impl IntoView {
    let dock = area.dock;
    let host = dock.host().expect("a dock area has a host");
    let node = NodeRef::new();
    area.register(panel, node, |r: &mut Refs| &mut r.tabs);

    // Where a press that may become a drag started, and whether the middle button is down.
    let press = StoredValue::new_local(None::<(f32, f32)>);
    let middle = StoredValue::new_local(false);
    let active = Signal::derive_local(move || {
        dock.arranged
            .with(|a| a.group(group).is_some_and(|g| g.active == panel))
    });
    let label = {
        let host = host.clone();
        move || (host.title)(panel)
    };
    let modified = {
        let host = host.clone();
        move || (host.modified)(panel)
    };
    let lifted = move || {
        area.drag.with(|d| {
            d.as_ref().is_some_and(|d| {
                d.panel == panel && !matches!(d.phase, Phase::Reorder { .. } | Phase::Cancelled)
            })
        })
    };

    view! {
        ContextMenu {
            ContextMenuTrigger(class = "kd-tab-slot") {
                control(
                    node_ref = node,
                    class = "kd-tab",
                    tabindex = move || if active.get() { Focus::Sequential } else { Focus::Programmatic },
                    a11y:role = {Role::Tab},
                    a11y:label = label,
                    a11y:selected = active,
                    attr:data-active = move || flag(active.get()),
                    attr:data-focused = move || flag(active.get() && dock.focused() == Some(panel)),
                    attr:data-modified = move || flag(modified()),
                    attr:data-lifted = move || flag(lifted()),
                    on:pointer_down = move |ev| match ev.button {
                        Some(PointerButton::Primary) => {
                            // A tab's press is its own, not the bar's (which may move the window).
                            ev.stop_propagation();
                            // Captured at once, so a fast first motion that leaves the tab still drags it.
                            ev.capture_pointer();
                            press.set_value(Some((ev.position.x.0, ev.position.y.0)));
                            dock.activate(panel);
                        }
                        Some(PointerButton::Middle) => {
                            middle.set_value(true);
                            ev.prevent_default();
                        }
                        _ => {}
                    },
                    on:pointer_move = move |ev| {
                        let Some((x0, y0)) = press.get_value() else { return };
                        let (x, y) = (ev.position.x.0, ev.position.y.0);
                        if area.drag.with_untracked(Option::is_none) {
                            if (x - x0).abs() + (y - y0).abs() < DRAG_START {
                                return;
                            }
                            area.begin_drag(panel, group, x, y);
                        } else {
                            area.drag_to(x, y);
                        }
                    },
                    on:pointer_up = move |ev| {
                        if ev.button == Some(PointerButton::Middle) {
                            if middle.get_value() {
                                middle.set_value(false);
                                dock.request_close(panel);
                            }
                            return;
                        }
                        if press.get_value().is_none() {
                            return;
                        }
                        press.set_value(None);
                        ev.release_pointer();
                        if area.drag.with_untracked(|d| d.is_some_and(|d| d.panel == panel)) {
                            area.drag_to(ev.position.x.0, ev.position.y.0);
                            area.end_drag();
                        }
                    },
                    on:pointer_cancel = move |ev| {
                        press.set_value(None);
                        middle.set_value(false);
                        ev.release_pointer();
                        area.drag.set(None);
                    },
                    on:key_down = move |ev| {
                        let tabs = dock.state.with_untracked(|s| {
                            s.group_of(panel).map(|(_, g)| g.tabs.clone()).unwrap_or_default()
                        });
                        let at = tabs.iter().position(|p| *p == panel).unwrap_or(0);
                        let next = match &ev.key {
                            Key::Named(NamedKey::ArrowLeft) => at.checked_sub(1),
                            Key::Named(NamedKey::ArrowRight) => (at + 1 < tabs.len()).then_some(at + 1),
                            Key::Named(NamedKey::Home) => Some(0),
                            Key::Named(NamedKey::End) => tabs.len().checked_sub(1),
                            _ => return,
                        };
                        ev.prevent_default();
                        ev.stop_propagation();
                        if let Some(other) = next.and_then(|i| tabs.get(i).copied()) {
                            dock.show(other, false);
                            if let Some(node) = area.refs.with_value(|r| r.tabs.get(&other).copied()) {
                                node.focus();
                            }
                        }
                    }
                ) {
                    TabTitle(area = area, panel = panel, host = host.clone())
                    CloseSlot(area = area, panel = panel)
                }
            }
            ContextMenuContent(class = "kd-menu") {
                PanelMenu(dock = dock, group = group, panel = panel)
            }
        }
    }
}
