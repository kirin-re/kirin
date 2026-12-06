//! A group's tab bar.

use zgui::prelude::*;
use zgui::{component, view};

use crate::PanelId;
use crate::model::tree::NodeId;
use crate::view::area::{Area, Refs};
use crate::view::controls::{Corner, GroupControlsProps, at_top_corner};
use crate::view::insert_marker::InsertMarkerProps;
use crate::view::tab::DockTabProps;

/// Shows the tabs and controls of group `id`.
///
/// A group of one panel shows its tab as a title.
#[component]
pub fn TabStrip(area: Area, id: NodeId) -> impl IntoView {
    let dock = area.dock;
    let strip = NodeRef::new();
    area.register(id, strip, |r: &mut Refs| &mut r.strips);
    let host = dock.host();
    let start_corner = host.as_ref().and_then(|h| h.start_corner.clone());
    let has_start_corner = start_corner.is_some();
    let bar = move |ev: &mut EventCx<'_, events::PointerDown>| {
        if ev.button == Some(PointerButton::Primary)
            && let Some(pressed) = host.as_ref().and_then(|h| h.bar_pressed.clone())
        {
            pressed(ev);
        }
    };

    view! {
        row(
            class = "kd-strip",
            on:pointer_down = bar
        ) {
            if move || has_start_corner && at_top_corner(area, id, Corner::Start) {
                row(class = "kd-corner") {
                    {start_corner.as_ref().map(|corner| corner())}
                }
            }
            row(node_ref = strip, class = "kd-tabs", a11y:role = {Role::TabList}) {
                for panel in move || dock.tabs_in(id), key = |panel: &PanelId| *panel {
                    DockTab(area = area, group = id, panel = panel)
                }
                InsertMarker(area = area, id = id)
            }
            GroupControls(area = area, id = id)
        }
    }
}
