//! Draws the title of the dragged tab next to the pointer.

use zgui::prelude::*;
use zgui::{component, view};

use crate::view::area::{Area, flag};
use crate::view::drag::{Drag, Phase};

/// Shows the title of the dragged tab next to the pointer, along with what releasing it would do.
///
/// It appears once the tab has left its tab bar, and takes no space and no presses.
#[component]
pub fn DragGhost(area: Area) -> impl IntoView {
    let dock = area.dock;
    let lifted = move || {
        area.drag
            .get()
            .filter(|d| matches!(d.phase, Phase::Over(_) | Phase::Outside))
    };
    // The pointer in the field's pixels.
    let at = move |pick: fn(&Drag, (f32, f32)) -> f32| {
        let drag = lifted()?;
        let field = area.field_px()?;
        Some(format!("{:.1}px", pick(&drag, (field.x, field.y))))
    };
    let title = move || {
        let drag = lifted()?;
        dock.host().map(|host| (host.title)(drag.panel))
    };
    let hint = move || lifted().map(|d| area.hint(&d));

    view! {
        column(
            class = "kd-ghost",
            a11y:hidden = true,
            attr:data-shown = move || flag(lifted().is_some()),
            attr:data-target = move || flag(lifted().is_some_and(|d| !matches!(d.phase, Phase::Over(None)))),
            style:left = move || at(|d, f| d.x - f.0 + 14.0),
            style:top = move || at(|d, f| d.y - f.1 + 12.0)
        ) {
            text(class = "kd-ghost__title") {{title}}
            text(class = "kd-ghost__hint") {{hint}}
        }
    }
}
