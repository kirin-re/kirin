//! Builds the menu of a panel: the group's ⋯ menu shows it for the shown panel, and a tab's context
//! menu for the tab's panel. The host's items for the panel come first, then the dock's own items.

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

/// Shows the ⋯ menu of group `id`, which holds the menu of the panel the group shows.
#[component]
pub fn GroupMenu(area: Area, id: NodeId) -> impl IntoView {
    let dock = area.dock;
    let shown = move || dock.arranged.with(|a| a.group(id).map(|g| g.active));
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
                {move || shown().map(|panel| view! { PanelMenu(dock = dock, group = id, panel = panel) }.into_view())}
            }
        }
    }
}

/// Shows the items of the menu of `panel`, which group `group` holds.
#[component]
pub fn PanelMenu(dock: Dock, group: NodeId, panel: PanelId) -> impl IntoView {
    let act = move |run: fn(Dock, NodeId, PanelId)| {
        UnsyncCallback::new(move |()| run(dock, group, panel))
    };
    let alone = Signal::derive_local(move || {
        dock.arranged
            .with(|a| a.group(group).is_none_or(|g| g.tabs.len() < 2))
    });
    let region = move || dock.arranged.with(|a| a.group(group).map(|g| g.region));
    // Disabled while the panel may not close.
    let closable = Signal::derive_local(move || match dock.host() {
        Some(host) => !(host.closable)(panel),
        None => false,
    });
    let host_items = dock.host().map(|host| (host.menu)(panel));
    let side = move || match region() {
        Some(Region::Side(side)) => Some(side),
        _ => None,
    };

    view! {
        {host_items}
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
            MenuItem(on_select = move_to(dock, panel, target)) {{move_label(target)}}
        }
        if move || side().is_some() {
            MenuSeparator()
            MenuItem(on_select = UnsyncCallback::new(move |()| {
                if let Some(Region::Side(side)) = dock.state.with_untracked(|s| s.group(group).map(|(r, _)| r)) {
                    dock.toggle_side(side);
                }
            })) {
                {move || format!("Collapse {}", side().map_or("", Side::label))}
            }
        }
    }
}

/// Moves `panel` into a new group beside group `id`.
fn split(dock: Dock, id: NodeId, panel: PanelId, zone: Zone) {
    dock.land(panel, Landing::Beside { group: id, zone });
}

/// Moves `panel` to `target`.
fn move_to(dock: Dock, panel: PanelId, target: Region) -> UnsyncCallback<()> {
    UnsyncCallback::new(move |()| {
        let place = match target {
            Region::Center => Place::Center,
            Region::Side(side) => Place::Side(side),
        };
        dock.move_to(panel, place);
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
