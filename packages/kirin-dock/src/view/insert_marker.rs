//! Shows where a dragged tab would go among a group's tabs.

use zgui::prelude::*;
use zgui::{component, view};

use crate::model::tree::NodeId;
use crate::view::area::{Area, flag};

/// Shows a thin line where a dragged tab would go among the tabs of group `id`.
#[component]
pub fn InsertMarker(area: Area, id: NodeId) -> impl IntoView {
    let x = move || {
        area.drag
            .with(|d| d.as_ref().and_then(|d| area.marker_x(id, d)))
    };

    view! {
        box(
            class = "kd-marker",
            a11y:hidden = true,
            attr:data-shown = move || flag(x().is_some()),
            style:left = move || x().map(|x| format!("{:.1}px", x - 1.0))
        )
    }
}
