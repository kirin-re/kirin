//! The controls at the end of a group's tab bar, and the corner slots the host fills.

use zgui::prelude::*;
use zgui::{component, view};

use crate::model::tree::NodeId;
use crate::view::area::Area;
use crate::view::group_menu::GroupMenuProps;
use crate::view::tab_search::TabSearchProps;

/// Shows the tab search and the group menu of group `id`.
///
/// The tab search appears for two tabs or more. The controls sit in the dock's top right corner,
/// before what the host puts there.
#[component]
pub fn GroupControls(area: Area, id: NodeId) -> impl IntoView {
    let dock = area.dock;
    let corner = dock.host().and_then(|h| h.end_corner.clone());
    let has_corner = corner.is_some();
    view! {
        row(
            class = "kd-controls",
            on:pointer_down = |ev: &mut EventCx<'_, events::PointerDown>| ev.stop_propagation()
        ) {
            if move || dock.tabs_in(id).len() > 1 {
                TabSearch(area = area, id = id)
            }
            GroupMenu(area = area, id = id)
            if move || has_corner && at_top_corner(area, id, Corner::End) {
                row(class = "kd-corner") {
                    {corner.as_ref().map(|corner| corner())}
                }
            }
        }
    }
}

/// One of the two top corners of the dock.
#[derive(Clone, Copy)]
pub enum Corner {
    Start,
    End,
}

/// Returns true if group `id` is the shown group in the top `corner` of the dock.
pub fn at_top_corner(area: Area, id: NodeId, corner: Corner) -> bool {
    let size = area.size.get();
    area.dock.arranged.with(|a| {
        let top: Vec<(NodeId, [f64; 4])> = a
            .groups
            .iter()
            .filter(|g| !g.collapsed)
            .map(|g| (g.id, g.rect.resolve(size)))
            .filter(|(_, r)| r[1] < 0.5)
            .collect();
        let edge = |r: &[f64; 4]| match corner {
            Corner::Start => -r[0],
            Corner::End => r[0] + r[2],
        };
        let outermost = top.iter().map(|(_, r)| edge(r)).fold(f64::MIN, f64::max);
        top.iter()
            .any(|(g, r)| *g == id && (edge(r) - outermost).abs() < 0.5)
    })
}
