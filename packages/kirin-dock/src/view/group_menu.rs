//! Builds the ⋯ menu of a group. The host's items for the shown panel come first, then the dock's
//! own items.

use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;
use zgui::{component, view};
use zgui_ui::prelude::*;
use zgui_ui_icons::prelude::*;
use zgui_ui_icons::set::ui::ELLIPSIS;

use crate::PanelId;
use crate::dock::Dock;
use crate::model::place::{Place, Region, Side};
use crate::model::state::Landing;
use crate::model::tree::{NodeId, Zone};
use crate::view::area::Area;

/// Shows the menu of group `id`, which acts on the panel it shows when an item is chosen.
#[component]
pub fn GroupMenu(area: Area, id: NodeId) -> impl IntoView {
    let dock = area.dock;
    let shown = move || {
        dock.state
            .with_untracked(|s| s.group(id).map(|(_, g)| g.active))
    };
    let act = move |run: fn(Dock, NodeId, PanelId)| {
        UnsyncCallback::new(move |()| {
            if let Some(panel) = shown() {
                run(dock, id, panel);
            }
        })
    };
    let alone = Signal::derive_local(move || {
        dock.arranged
            .with(|a| a.group(id).is_none_or(|g| g.tabs.len() < 2))
    });
    let region = move || dock.arranged.with(|a| a.group(id).map(|g| g.region));
    // Disabled while the shown panel may not close.
    let closable = Signal::derive_local(move || {
        let panel = dock.arranged.with(|a| a.group(id).map(|g| g.active));
        match (panel, dock.host()) {
            (Some(panel), Some(host)) => !(host.closable)(panel),
            _ => false,
        }
    });
    let host_items = move || {
        let host = dock.host()?;
        shown().map(|panel| (host.menu)(panel))
    };
    let side = move || match region() {
        Some(Region::Side(side)) => Some(side),
        _ => None,
    };

    view! {
        DropdownMenu {
            DropdownMenuTrigger(
                variant = ButtonVariant::Ghost,
                size = ButtonSize::IconXs,
                class = "kd-control",
                a11y:label = "Group menu"
            ) {
                Icon(icon = ELLIPSIS, size = IconSize::Sm)
            }
            DropdownMenuContent(class = "kd-menu") {
                {host_items()}
                MenuSeparator()
                MenuItem(disabled = closable, on_select = act(|dock, _, p| dock.request_close(p))) {"Close"}
                MenuItem(disabled = alone, on_select = act(|dock, _, p| dock.close_others(p))) {
                    "Close others"
                }
                MenuSeparator()
                MenuItem(disabled = alone, on_select = act(|dock, id, p| split(dock, id, p, Zone::Right))) {
                    "Split right"
                }
                MenuItem(disabled = alone, on_select = act(|dock, id, p| split(dock, id, p, Zone::Bottom))) {
                    "Split down"
                }
                for target in move || others(region()), key = |r: &Region| *r {
                    MenuItem(on_select = move_to(dock, shown, target)) {{move_label(target)}}
                }
                if move || side().is_some() {
                    MenuSeparator()
                    MenuItem(on_select = UnsyncCallback::new(move |()| {
                        if let Some(Region::Side(side)) = dock.state.with_untracked(|s| s.group(id).map(|(r, _)| r)) {
                            dock.toggle_side(side);
                        }
                    })) {
                        {move || format!("Collapse {}", side().map_or("", Side::label))}
                    }
                }
            }
        }
    }
}

/// Moves the panel `id` shows into a new group beside it.
fn split(dock: Dock, id: NodeId, panel: PanelId, zone: Zone) {
    dock.land(panel, Landing::Beside { group: id, zone });
}

/// Moves the shown panel to `target`.
fn move_to(
    dock: Dock,
    shown: impl Fn() -> Option<PanelId> + 'static,
    target: Region,
) -> UnsyncCallback<()> {
    UnsyncCallback::new(move |()| {
        if let Some(panel) = shown() {
            let place = match target {
                Region::Center => Place::Center,
                Region::Side(side) => Place::Side(side),
            };
            dock.move_to(panel, place);
        }
    })
}

fn move_label(target: Region) -> String {
    match target {
        Region::Center => "Move to center".to_owned(),
        Region::Side(side) => format!("Move to {}", side.label()),
    }
}

/// Returns the regions other than `region`.
fn others(region: Option<Region>) -> Vec<Region> {
    Region::ALL
        .into_iter()
        .filter(|r| Some(*r) != region)
        .collect()
}
