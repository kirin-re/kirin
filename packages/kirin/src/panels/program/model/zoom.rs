//! Zooms the listing or the graph. The listing zooms between 60 % and 300 % and keeps one point in
//! place while it does.

use kirin_app::navigation::Presentation;
use zgui::prelude::*;

use super::ProgramModel;
use crate::panels::program::linear::viewport::{Position, row_height};

/// Ctrl+= and Ctrl+−'s step.
pub const STEP: f32 = 1.2;

impl ProgramModel {
    /// Zooms in for Ctrl+= and out for Ctrl+−.
    pub fn zoom(self, zoom_in: bool) {
        self.zoom_by(Some(if zoom_in { STEP } else { 1.0 / STEP }), None);
    }

    /// Zooms the current presentation by `factor`, or back to 100 % when `factor` is `None`.
    ///
    /// The zoom eases into place, whether it comes from Ctrl+± and Ctrl+0 or from a wheel step with
    /// Ctrl held. The listing keeps the point `anchor` still, given as x and y from its top left
    /// corner. For Ctrl+wheel this is the pointer. Without an anchor, the cursor row stays in place
    /// if it is visible, and otherwise the top left corner of the view does.
    pub fn zoom_by(self, factor: Option<f32>, anchor: Option<(f32, f32)>) {
        if self.presentation.get_untracked() == Presentation::Graph {
            crate::panels::program::graph::host::zoom_by(self, factor, anchor);
            return;
        }
        let Some(timers) = self.timers.get_value() else {
            return self.zoom_now(factor, anchor);
        };
        // The listing as it is laid out, and how a running zoom shows it scaled for now.
        let committed = self.zoom.get_untracked();
        let (shown, anchor) = match self.zoom_preview.get_untracked() {
            Some((ratio, x, y)) => (committed * ratio, (x, y)),
            None => (committed, self.zoom_anchor(anchor)),
        };
        // More steps on the way go on from where the running zoom was going.
        let base = self
            .zoom_target
            .get_value()
            .filter(|_| self.zoom_motion.running())
            .unwrap_or(shown);
        let target = factor.map_or(1.0, |factor| (base * factor).clamp(0.6, 3.0));
        if target == shown && self.zoom_preview.get_untracked().is_none() {
            return;
        }
        self.zoom_target.set_value(Some(target));
        // Frames scale what is laid out about the anchor, which costs no layout; the end lays
        // the listing out at the new zoom once, on whole device pixels.
        self.zoom_motion.run(
            &timers,
            crate::panels::program::graph::motion::DURATION,
            move |p| {
                if p >= 1.0 {
                    self.zoom_preview.set(None);
                    self.apply_zoom(target, Some(anchor));
                } else {
                    let scale = shown + (target - shown) * p as f32;
                    self.zoom_preview
                        .set(Some((scale / committed, anchor.0, anchor.1)));
                }
            },
        );
    }

    /// Returns the point a zoom keeps still.
    ///
    /// That is `anchor` when given, the cursor row while it is visible, and the top left otherwise.
    fn zoom_anchor(self, anchor: Option<(f32, f32)>) -> (f32, f32) {
        if let Some(anchor) = anchor {
            return anchor;
        }
        let geometry = self.geometry.get_untracked();
        let height = f64::from(row_height(self.zoom.get_untracked(), geometry.scale));
        let viewport = self.viewport_now();
        let y = self
            .view
            .with_untracked(|v| v.listing.row_for_address(v.selected_address()))
            .map(|row| Position::at(row).distance_from(viewport.top) * height)
            .filter(|y| *y >= 0.0 && *y + height <= f64::from(geometry.height))
            .unwrap_or(0.0);
        (0.0, y as f32)
    }

    /// Lays out a zoom that was shown scaled when its motion stopped short.
    ///
    /// That happens when another zoom starts at once, or the listing goes away.
    pub fn settle_zoom(self) {
        self.zoom_motion.stop();
        if let Some(Some((ratio, x, y))) = self.zoom_preview.try_get_untracked() {
            self.zoom_preview.set(None);
            self.apply_zoom(self.zoom.get_untracked() * ratio, Some((x, y)));
        }
    }

    /// Zooms at once like [`zoom_by`](Self::zoom_by), for a touchpad's continuous zoom.
    pub fn zoom_now(self, factor: Option<f32>, anchor: Option<(f32, f32)>) {
        self.settle_zoom();
        let old_scale = self.zoom.get_untracked();
        self.apply_zoom(
            factor.map_or(1.0, |factor| (old_scale * factor).clamp(0.6, 3.0)),
            anchor,
        );
    }

    /// Shows the listing at `scale`, keeping `anchor` (see [`zoom_by`](Self::zoom_by)) still.
    fn apply_zoom(self, scale: f32, anchor: Option<(f32, f32)>) {
        let old_scale = self.zoom.get_untracked();
        let scale = scale.clamp(0.6, 3.0);
        if scale == old_scale {
            return;
        }
        let geometry = self.geometry.get_untracked();
        let old_height = f64::from(row_height(old_scale, geometry.scale));
        let new_height = f64::from(row_height(scale, geometry.scale));
        let viewport = self.viewport_now();
        let anchor_x = anchor.map_or(0.0, |(x, _)| x.max(0.0));
        let anchor_y = anchor.map(|(_, y)| f64::from(y)).unwrap_or_else(|| {
            self.view
                .with_untracked(|v| v.listing.row_for_address(v.selected_address()))
                .map(|row| Position::at(row).distance_from(viewport.top) * old_height)
                .filter(|y| *y >= 0.0 && *y + old_height <= f64::from(geometry.height))
                .unwrap_or(0.0)
        });
        self.view
            .update(|v| v.navigation.current.viewport.linear_scale = scale);
        let top = viewport
            .top
            .advance(anchor_y / old_height - anchor_y / new_height, viewport.rows);
        self.set_top(top);
        // Content widths scale with the zoom: keep the column under the pointer (or the left
        // edge) where it was.
        let old_left = self.left.get_untracked().max(0.0);
        self.left
            .set(((old_left + anchor_x) * scale / old_scale - anchor_x).max(0.0));
    }
}
