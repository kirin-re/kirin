//! The frame of a group, with its background and tab bar, placed where the layout puts it.

use zgui::prelude::*;
use zgui::{component, view};

use crate::model::tree::NodeId;
use crate::view::area::{Area, Refs, flag};
use crate::view::strip::TabStripProps;

/// Shows the frame of one group, placed where the layout puts it.
///
/// The panels in it are not children of the frame. Their bodies are placed over it separately, so
/// moving a tab to another group moves only rectangles.
#[component]
pub fn GroupFrame(area: Area, id: NodeId) -> impl IntoView {
    let dock = area.dock;
    let node = NodeRef::new();
    area.register(id, node, |r: &mut Refs| &mut r.frames);

    let size = area.size;
    let rect = Memo::new(move |_| {
        let size = size.get();
        dock.arranged
            .with(|a| a.group(id).map(|g| g.rect.css(size)))
    });
    let side = move |edge: usize| rect.with(|r| r.as_ref().map(|r| r[edge].clone()));
    let region = move || {
        dock.arranged
            .with(|a| a.group(id).map(|g| g.region.key().to_owned()))
    };
    let collapsed = move || {
        dock.arranged
            .with(|a| a.group(id).is_some_and(|g| g.collapsed))
    };

    view! {
        column(
            node_ref = node,
            class = "kd-frame",
            style:left = move || side(0),
            style:top = move || side(1),
            style:width = move || side(2),
            style:height = move || side(3),
            attr:data-region = region,
            attr:data-collapsed = move || flag(collapsed()),
            attr:data-focused = move || flag(dock.group_focused(id))
        ) {
            TabStrip(area = area, id = id)
        }
    }
}
