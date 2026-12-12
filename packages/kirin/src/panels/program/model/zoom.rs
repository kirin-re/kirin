//! Listing and graph zoom.
//!
//! The user can zoom the listing or the graph. The listing zooms between 60 % and 300 % and holds
//! one point in place while it does.
//!
//! Scaling the rows as they are laid out costs no restyle or layout. The rows are laid out again at
//! the new zoom once a zoom settles far enough from the zoom at which they were laid out.
//! [`keeps_layout`] decides how far is far enough.

use kirin_app::navigation::Presentation;
use zgui::prelude::*;

use super::ProgramModel;
use crate::panels::program::graph::motion::{self, keeps_layout};
use crate::panels::program::linear::viewport::Position;

/// Factor by which one Ctrl+= or Ctrl+− step changes the zoom.
pub const STEP: f32 = 1.2;

/// Creates the zoom at which the listing is laid out.
///
/// The layout zoom does not change while `gesture` is set, so a zoom in progress costs no layout.
/// Otherwise, it follows `zoom` once [`keeps_layout`] reports that the two are too far apart.
pub(super) fn layout_zoom(
    zoom: Memo<f32>,
    gesture: RwSignal<Option<(f32, f32)>, LocalStorage>,
) -> Memo<f32> {
    Memo::new(move |laid_out: Option<&f32>| {
        let zoom = zoom.get();
        let moving = gesture.with(Option::is_some);
        match laid_out {
            Some(&laid_out) if moving || keeps_layout(zoom, laid_out) => laid_out,
            _ => zoom,
        }
    })
}

impl ProgramModel {
    /// Zooms in for Ctrl+= and out for Ctrl+−.
    pub fn zoom(self, zoom_in: bool) {
        self.zoom_by(Some(if zoom_in { STEP } else { 1.0 / STEP }), None);
    }

    /// Zooms the current presentation by `factor`, or back to 100 % if `factor` is `None`.
    ///
    /// The zoom eases into place, whether it comes from Ctrl+± and Ctrl+0 or from a wheel step with
    /// Ctrl held. The zoom holds the point `anchor` in place, given as x and y from the top left
    /// corner of the listing. For Ctrl+wheel, this is the pointer. Without an anchor, the cursor
    /// row is held in place while it is visible. Otherwise, the top left corner is held in place.
    pub fn zoom_by(self, factor: Option<f32>, anchor: Option<(f32, f32)>) {
        if self.presentation.get_untracked() == Presentation::Graph {
            self.graph.zoom(factor);
            return;
        }
        let Some(timers) = self.timers.get_value() else {
            return self.zoom_now(factor, anchor);
        };
        // A settle that is still pending would end the motion that starts here.
        self.zoom_settle.cancel();
        let shown = self.zoom.get_untracked();
        let anchor = self.begin_zoom(anchor);
        // Further steps continue from the target of the running zoom.
        let base = self
            .zoom_target
            .get_value()
            .filter(|_| self.zoom_motion.running())
            .unwrap_or(shown);
        let target = factor.map_or(1.0, |factor| (base * factor).clamp(0.6, 3.0));
        if target == shown {
            return self.settle_zoom_later(&timers);
        }
        self.zoom_target.set_value(Some(target));
        self.zoom_motion
            .run(&timers.clone(), motion::DURATION, move |p| {
                self.apply_zoom(shown + (target - shown) * p as f32, anchor);
                if p >= 1.0 {
                    self.settle_zoom_later(&timers);
                }
            });
    }

    /// Zooms at once like [`zoom_by`](Self::zoom_by) for the continuous zoom of a touchpad.
    ///
    /// The zoom settles once the gesture pauses for [`motion::SETTLE`].
    pub fn zoom_now(self, factor: Option<f32>, anchor: Option<(f32, f32)>) {
        let target = factor.map_or(1.0, |factor| self.zoom.get_untracked() * factor);
        let Some(timers) = self.timers.get_value() else {
            // Without a frame clock, nothing is shown yet, so the zoom settles at once.
            return self.apply_zoom(target, self.zoom_anchor(anchor));
        };
        self.zoom_motion.stop();
        let anchor = self.begin_zoom(anchor);
        self.apply_zoom(target, anchor);
        self.settle_zoom_later(&timers);
    }

    /// Returns the point that the zoom in progress holds in place, and starts a zoom if there is
    /// none.
    fn begin_zoom(self, anchor: Option<(f32, f32)>) -> (f32, f32) {
        if let Some(held) = self.zoom_gesture.get_untracked() {
            return held;
        }
        let anchor = self.zoom_anchor(anchor);
        self.zoom_gesture.set(Some(anchor));
        anchor
    }

    /// Returns the point that a zoom holds in place.
    ///
    /// That point is `anchor` if given, the cursor row while it is visible, or else the top
    /// left.
    fn zoom_anchor(self, anchor: Option<(f32, f32)>) -> (f32, f32) {
        if let Some((x, y)) = anchor {
            return (x.max(0.0), y);
        }
        let height = f64::from(self.row_height_untracked());
        let screen = f64::from(self.geometry.get_untracked().height);
        let viewport = self.viewport_untracked();
        let y = self
            .view
            .with_untracked(|v| v.listing.row_for_address(v.selected_address()))
            .map(|row| Position::at(row).distance_from(viewport.top) * height)
            .filter(|y| *y >= 0.0 && *y + height <= screen)
            .unwrap_or(0.0);
        (0.0, y as f32)
    }

    fn settle_zoom_later(self, timers: &Timers) {
        self.zoom_settle
            .after_pause(timers, move || self.settle_zoom());
    }

    /// Ends the zoom in progress and lays the listing out again if it settled far enough away.
    ///
    /// The point that the zoom held in place is kept on the same row across the new layout. Pausing
    /// zoom input and closing the listing both call this.
    pub fn settle_zoom(self) {
        self.zoom_motion.stop();
        self.zoom_settle.cancel();
        let Some(Some((_, y))) = self.zoom_gesture.try_get_untracked() else {
            return;
        };
        let before = self.row_height_untracked();
        self.zoom_gesture.set(None);
        // Rows laid out again snap to whole device pixels, so their height can change a little.
        self.keep_still(y, before, self.row_height_untracked());
    }

    /// Shows the listing at `scale` and holds `anchor` in place.
    fn apply_zoom(self, scale: f32, (anchor_x, anchor_y): (f32, f32)) {
        let old_scale = self.zoom.get_untracked();
        let scale = scale.clamp(0.6, 3.0);
        if scale == old_scale {
            return;
        }
        let old_height = self.row_height_untracked();
        self.view
            .update(|v| v.navigation.current.viewport.linear_scale = scale);
        self.keep_still(anchor_y, old_height, self.row_height_untracked());
        // Content widths scale with the zoom. The column under the anchor is kept where it was.
        let old_left = self.left.get_untracked().max(0.0);
        self.left
            .set(((old_left + anchor_x) * scale / old_scale - anchor_x).max(0.0));
    }

    /// Scrolls so that the row under the point `y` pixels below the top is unchanged when the row
    /// height changes from `old_height` to `new_height`.
    fn keep_still(self, y: f32, old_height: f32, new_height: f32) {
        if old_height == new_height {
            return;
        }
        let (y, old_height, new_height) =
            (f64::from(y), f64::from(old_height), f64::from(new_height));
        let viewport = self.viewport_untracked();
        let top = viewport
            .top
            .advance(y / old_height - y / new_height, viewport.rows);
        self.set_top(top);
    }
}
