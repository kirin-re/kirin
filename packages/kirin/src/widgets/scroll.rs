//! Keeps a row of a virtualized list in view.

use zgui::geom::{DevicePx, Point};
use zgui::prelude::*;

/// Scrolls `viewport` the least it takes to show row `index` of rows `row` CSS pixels tall.
pub fn reveal_row(viewport: NodeRef, index: usize, row: f32) {
    if !viewport.is_bound() {
        return;
    }
    let position = viewport.scroll_position();
    let scale = viewport.scale();
    let top = index as f32 * row * scale;
    let bottom = top + row * scale;
    let shown = position.scrollport.height.0;
    let offset = position.offset.y.0;
    let target = if top < offset {
        top
    } else if bottom > offset + shown {
        bottom - shown
    } else {
        return;
    };
    viewport.scroll_to(
        ScrollTarget::Offset(Point::new(position.offset.x, DevicePx(target))),
        ScrollBehavior::Instant,
    );
}

/// Keeps the row that `row` returns in view in the list `viewport`, of rows `size` CSS pixels
/// tall.
///
/// Reveals the row again whenever `row` changes, `nudge` is bumped or the list is resized, once
/// the list has a height. `row` is read tracked.
pub fn follow_row(
    viewport: NodeRef,
    size: f32,
    nudge: RwSignal<u64, LocalStorage>,
    row: impl Fn() -> Option<usize> + 'static,
) {
    let height = viewport.observe_border_size();
    let effect = zgui::reactive::RenderEffect::new(move |_| {
        nudge.track();
        let wanted = row();
        if height.get().is_none_or(|size| size.height.0 <= 0.0) {
            return;
        }
        if let Some(index) = wanted {
            reveal_row(viewport, index, size);
        }
    });
    on_cleanup_local(move || drop(effect));
}
