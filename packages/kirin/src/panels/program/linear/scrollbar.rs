//! Thin scrollbars are drawn over the listing.
//!
//! The vertical scrollbar appears when the minimap is hidden. The horizontal one appears when the
//! content is wider than the listing. Each scrollbar represents the whole listing. A dragged thumb
//! follows the pointer anywhere in the window, because the press captures the pointer.

use zgui::prelude::*;

use super::viewport::{Position, Viewport};
use crate::panels::program::model::ProgramModel;

/// Returns the offset and length of the thumb along a track of `track` pixels.
///
/// The content is `total` units long, and the `visible` units from `start` are shown.
pub fn thumb(track: f32, total: f64, visible: f64, start: f64) -> (f32, f32) {
    if total <= 0.0 || track <= 0.0 {
        return (0.0, track.max(0.0));
    }
    let length = ((visible / total).clamp(0.0, 1.0) as f32 * track).max(20.0_f32.min(track));
    let room = (total - visible).max(0.0);
    let offset = if room > 0.0 {
        ((start / room).clamp(0.0, 1.0) as f32) * (track - length)
    } else {
        0.0
    };
    (offset, length)
}

#[component]
pub fn VerticalScrollbar(model: ProgramModel, viewport: Memo<Viewport>) -> impl IntoView {
    let track = NodeRef::new();
    let grab = StoredValue::new_local(None::<f32>);
    let geometry = move || {
        let viewport = viewport.get();
        let total = viewport.rows as f64;
        let visible = viewport.fit();
        let start = viewport.top.row() as f64 + viewport.top.fraction();
        thumb(viewport.height, total + visible, visible, start)
    };
    let scroll_to = move |y: f32| {
        let Some(bounds) = track.window_bounds() else {
            return;
        };
        let scale = track.scale().max(0.1);
        let height = bounds.size.height.0 / scale;
        let viewport = viewport.get_untracked();
        let (_, length) = thumb(
            height,
            viewport.rows as f64 + viewport.fit(),
            viewport.fit(),
            0.0,
        );
        let room = (height - length).max(1.0);
        let at = (y - bounds.origin.y.0 / scale - grab.get_value().unwrap_or(length / 2.0)) / room;
        let row = (f64::from(at.clamp(0.0, 1.0)) * viewport.rows.saturating_sub(1) as f64) as u64;
        model.scroll_to(viewport.clamp(Position::at(row)));
    };
    view! {
        box(
            node_ref = track,
            class = "kl-scrollbar kl-scrollbar-vertical",
            on:pointer_down = move |ev| {
                ev.stop_propagation();
                ev.capture_pointer();
                let (offset, length) = geometry();
                let y = track
                    .window_bounds()
                    .map_or(0.0, |b| ev.position.y.0 - b.origin.y.0 / track.scale().max(0.1));
                grab.set_value(Some(if y >= offset && y <= offset + length { y - offset } else { length / 2.0 }));
                scroll_to(ev.position.y.0);
            },
            on:pointer_move = move |ev| {
                if grab.get_value().is_some() {
                    scroll_to(ev.position.y.0);
                }
            },
            on:pointer_up = move |ev| {
                grab.set_value(None);
                ev.release_pointer();
            }
        ) {
            box(
                class = "kl-scrollbar-thumb",
                style:top = move || Some(format!("{}px", geometry().0)),
                style:height = move || Some(format!("{}px", geometry().1))
            )
        }
    }
}

#[component]
pub fn HorizontalScrollbar(model: ProgramModel, content: Memo<f32>) -> impl IntoView {
    let track = NodeRef::new();
    let grab = StoredValue::new_local(None::<f32>);
    let shown = move || content.get() > model.geometry.with(|g| g.width) + 1.0;
    let geometry = move || {
        let width = model.geometry.with(|g| g.width);
        thumb(
            width,
            f64::from(content.get()),
            f64::from(width),
            f64::from(model.left.get()),
        )
    };
    let scroll_to = move |x: f32| {
        let Some(bounds) = track.window_bounds() else {
            return;
        };
        let scale = track.scale().max(0.1);
        let width = bounds.size.width.0 / scale;
        let total = content.get_untracked();
        let (_, length) = thumb(width, f64::from(total), f64::from(width), 0.0);
        let room = (width - length).max(1.0);
        let at = (x - bounds.origin.x.0 / scale - grab.get_value().unwrap_or(length / 2.0)) / room;
        model
            .left
            .set(at.clamp(0.0, 1.0) * (total - width).max(0.0));
        model.left_pending.set(false);
    };
    view! {
        box(
            node_ref = track,
            class = "kl-scrollbar kl-scrollbar-horizontal",
            class:kl-hidden = move || !shown(),
            on:pointer_down = move |ev| {
                ev.stop_propagation();
                ev.capture_pointer();
                let (offset, length) = geometry();
                let x = track
                    .window_bounds()
                    .map_or(0.0, |b| ev.position.x.0 - b.origin.x.0 / track.scale().max(0.1));
                grab.set_value(Some(if x >= offset && x <= offset + length { x - offset } else { length / 2.0 }));
                scroll_to(ev.position.x.0);
            },
            on:pointer_move = move |ev| {
                if grab.get_value().is_some() {
                    scroll_to(ev.position.x.0);
                }
            },
            on:pointer_up = move |ev| {
                grab.set_value(None);
                ev.release_pointer();
            }
        ) {
            box(
                class = "kl-scrollbar-thumb",
                style:left = move || Some(format!("{}px", geometry().0)),
                style:width = move || Some(format!("{}px", geometry().1))
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::thumb;

    #[test]
    fn the_thumb_spans_the_visible_share_and_moves_with_it() {
        assert_eq!(thumb(100.0, 1000.0, 100.0, 0.0), (0.0, 20.0));
        assert_eq!(thumb(100.0, 200.0, 100.0, 100.0), (50.0, 50.0));
        assert_eq!(thumb(100.0, 50.0, 100.0, 0.0), (0.0, 100.0));
    }
}
