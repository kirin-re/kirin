//! Zooming the code between 60 % and 300 %.
//!
//! The user can zoom the code between 60 % and 300 %. Ctrl+=, Ctrl+−, and Ctrl+0 change the zoom.
//! Ctrl+wheel changes it around the pointer and keeps the line under the pointer in place.

use zgui::prelude::*;
use zgui_editor::{Command, ScrollCmd};

use crate::panels::decompiler::model::{Decompiler, ZOOM};

/// Returns `zoom` scaled by `factor` and clamped to the zoom bounds.
///
/// `None` resets the zoom to 100 %.
pub(crate) fn zoomed(zoom: f32, factor: Option<f32>) -> f32 {
    factor.map_or(1.0, |factor| {
        (zoom * factor).clamp(*ZOOM.start(), *ZOOM.end())
    })
}

/// Returns the top line after the lines grow by `ratio`. The top line is chosen so that `anchor`
/// stays at the same height.
///
/// `top` and `anchor` are fractional line numbers. The result is never negative.
pub(crate) fn anchored_top(top: f64, anchor: f64, ratio: f64) -> f64 {
    (anchor - (anchor - top) / ratio).max(0.0)
}

impl Decompiler {
    /// Scales the code by `factor`, or back to 100 % for `None`.
    ///
    /// Keeps the code under the window point `anchor` in place. Without an `anchor`, the top
    /// visible line stays where it is.
    pub(crate) fn zoom_by(self, factor: Option<f32>, anchor: Option<(f32, f32)>) {
        let old = self.zoom.get_untracked();
        let zoom = zoomed(old, factor);
        if zoom == old {
            return;
        }
        let ratio = f64::from(zoom / old);
        if let Some(handle) = self.editor.get_untracked() {
            let scroll = handle.scroll_state().get_untracked();
            let anchor_line = anchor
                .and_then(|(x, y)| handle.byte_for_point(x, y))
                .map(|byte| {
                    let line = self.document.with_value(|d| d.rope().byte_to_line(byte));
                    line as f64 + 0.5
                });
            let top = match anchor_line {
                Some(line) => anchored_top(scroll.target_line, line, ratio),
                None => scroll.target_line,
            };
            self.zoom.set(zoom);
            handle.command(Command::Scroll(ScrollCmd::ToExact {
                line: top,
                x_px: scroll.x_px * ratio,
            }));
        } else {
            self.zoom.set(zoom);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_stays_within_bounds_and_resets() {
        assert_eq!(zoomed(1.0, None), 1.0);
        assert_eq!(zoomed(2.9, Some(1.1)), 3.0);
        assert_eq!(zoomed(0.61, Some(1.0 / 1.1)), 0.6);
        assert!((zoomed(1.0, Some(1.1)) - 1.1).abs() < 1e-6);
    }

    #[test]
    fn the_anchored_line_keeps_its_place() {
        // Line 20 is ten lines below the top. At twice the size, it is five lines below.
        assert_eq!(anchored_top(10.0, 20.0, 2.0), 15.0);
        assert_eq!(anchored_top(10.0, 20.0, 0.5), 0.0);
        assert_eq!(anchored_top(0.0, 4.0, 1.0), 0.0);
    }
}
