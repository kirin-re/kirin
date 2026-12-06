//! Shows where a dragged tab would land.

use zgui::prelude::*;
use zgui::{component, view};

use crate::model::targets::Px;
use crate::view::area::{Area, flag};

/// Shows a translucent rectangle over the part of the dock a release would fill.
///
/// It is drawn for the pointer's benefit only, so it lets every press through. It glides between
/// targets.
#[component]
pub fn DropOverlay(area: Area) -> impl IntoView {
    let preview = move || area.drag.with(|d| d.and_then(|d| d.preview));
    let at = move |pick: fn(Px) -> f32| preview().map(|r| format!("{:.1}px", pick(r)));

    view! {
        box(
            class = "kd-preview",
            a11y:hidden = true,
            attr:data-shown = move || flag(preview().is_some()),
            style:left = move || at(|r| r.x),
            style:top = move || at(|r| r.y),
            style:width = move || at(|r| r.w),
            style:height = move || at(|r| r.h)
        )
    }
}
