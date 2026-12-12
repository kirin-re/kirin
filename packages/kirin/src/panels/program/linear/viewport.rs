//! Rows of the listing that are on screen.
//!
//! The listing tracks which of its rows are on screen.
//!
//! A listing can contain more rows than a pixel offset can address precisely. A raw image that
//! spans the 64-bit address space has rows near `u64::MAX`. The scroll position is therefore a
//! [`Position`], which consists of an exact top row and how much of that row is scrolled out
//! of view. Only differences between nearby rows are ever converted to floats.

use std::ops::Range;

pub use kirin_app::program_view::linear::scroll::Position;

/// Height of a listing row in CSS pixels at 100 % zoom, before it is snapped to device pixels.
pub const ROW_HEIGHT: f32 = 24.0;

/// Way in which a row is brought into view.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Reveal {
    /// Moves the row to the top edge, wherever it was.
    Top,
    /// Does not scroll if the row is fully visible. Otherwise, the row moves to the nearest edge.
    Nearest,
}

/// Visible part of a listing with the sizes that map its rows to pixels.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Viewport {
    /// Position at the top edge.
    pub top: Position,
    /// Number of rows in the listing.
    pub rows: u64,
    /// Height of the visible area in CSS pixels.
    pub height: f32,
    /// Height of one row in CSS pixels.
    ///
    /// It is a whole number of device pixels, as explained in [`row_height`]. That holds only when
    /// the listing is shown at the zoom at which it is laid out.
    pub row_height: f32,
}

impl Viewport {
    /// Returns the number of rows that fit in the visible area as a fraction.
    pub fn fit(&self) -> f64 {
        if self.row_height > 0.0 {
            (f64::from(self.height) / f64::from(self.row_height)).max(0.0)
        } else {
            0.0
        }
    }

    /// Returns the number of whole rows that fit, with a minimum of one.
    pub fn whole_rows(&self) -> u64 {
        (self.fit().floor() as u64).max(1)
    }

    /// Returns the largest top, which leaves blank space below the last row at the top edge.
    ///
    /// Any target can be brought to the top, including the last function of the listing.
    pub fn last_top(&self) -> Position {
        Position::at(self.rows.saturating_sub(1))
    }

    /// Returns `position` limited to the range from the first row to [`last_top`](Self::last_top).
    pub fn clamp(&self, position: Position) -> Position {
        if self.rows == 0 {
            return Position::default();
        }
        if position.distance_from(self.last_top()) > 0.0 {
            self.last_top()
        } else {
            position
        }
    }

    /// Returns the rows to build, which are the rows that are at least partly visible.
    pub fn window(&self) -> Range<u64> {
        let first = self.top.row().min(self.rows);
        let count = (self.fit() + self.top.fraction()).ceil() as u64 + 1;
        first..first.saturating_add(count).min(self.rows)
    }

    /// Returns this viewport with its pixel sizes multiplied by `factor`.
    ///
    /// Rows laid out at one zoom and shown at another are positioned in a viewport scaled by the
    /// ratio of the two zooms.
    pub fn scaled(&self, factor: f32) -> Self {
        Self {
            height: self.height * factor,
            row_height: self.row_height * factor,
            ..*self
        }
    }

    /// Returns the distance by which the built rows are shifted up in CSS pixels.
    ///
    /// That distance is the hidden part of the top row.
    pub fn offset(&self) -> f32 {
        (self.top.fraction() * f64::from(self.row_height)) as f32
    }

    /// Returns the top after scrolling by `pixels`. Positive values scroll down.
    pub fn scrolled(&self, pixels: f32) -> Position {
        if self.row_height <= 0.0 || !pixels.is_finite() {
            return self.top;
        }
        let delta = f64::from(pixels) / f64::from(self.row_height);
        self.clamp(self.top.advance(delta, self.rows))
    }

    /// Returns the top that brings `row` into view in the way that `how` selects.
    pub fn reveal(&self, row: u64, how: Reveal) -> Position {
        if self.rows == 0 {
            return Position::default();
        }
        let target = Position::at(row.min(self.rows - 1));
        match how {
            Reveal::Top => self.clamp(target),
            Reveal::Nearest => {
                let distance = target.distance_from(self.top);
                let visible = self.whole_rows() as f64;
                if distance < 0.0 {
                    self.clamp(target)
                } else if distance + 1.0 > visible {
                    self.clamp(target.advance(1.0 - visible, self.rows))
                } else {
                    self.top
                }
            }
        }
    }

    /// Returns the row at `y` CSS pixels below the top edge, or `None` if there is no row there.
    pub fn row_at(&self, y: f32) -> Option<u64> {
        if self.row_height <= 0.0 || !y.is_finite() || y < 0.0 {
            return None;
        }
        let rows = f64::from(y) / f64::from(self.row_height) + self.top.fraction();
        let row = self.top.row().checked_add(rows.floor() as u64)?;
        (row < self.rows).then_some(row)
    }

    /// Returns the offset of `row` below the top edge in CSS pixels.
    ///
    /// Returns `None` if the row is more than a million rows away from the top edge.
    pub fn y_of(&self, row: u64) -> Option<f32> {
        let distance = Position::at(row).distance_from(self.top);
        (distance.abs() < 1e6).then(|| (distance * f64::from(self.row_height)) as f32)
    }
}

/// Returns the height of a row at `zoom` in CSS pixels, snapped to whole device pixels at `scale`.
///
/// Layout rounds every edge to the device pixel grid. Rows counted with an unsnapped height drift
/// deep in a listing at fractional display scales.
pub fn row_height(zoom: f32, scale: f32) -> f32 {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    (ROW_HEIGHT * zoom * scale).round().max(1.0) / scale
}

/// Returns the height of a row shown at `zoom` when the rows are laid out at `layout`.
///
/// Rows are laid out on whole device pixels at `layout` and then scaled by `zoom / layout`.
pub fn shown_row_height(zoom: f32, layout: f32, scale: f32) -> f32 {
    row_height(layout, scale) * zoom / layout
}

/// Returns the rows that a drag scroll uses while a selection is dragged past an edge.
///
/// The result is `(top, next, edge)`. These are the current top row, the top row after one step up
/// (if `up` is true) or down, and the row at the edge to which the selection extends.
///
/// `count` is the number of rows in the listing, and `visible` is the number of whole rows on
/// screen.
pub fn drag_rows(top: u64, visible: u64, count: u64, up: bool) -> (u64, u64, u64) {
    let visible = visible.max(1);
    let next = if up {
        top.saturating_sub(1)
    } else {
        top.saturating_add(1)
            .min(count.saturating_sub(visible))
            .max(top)
    };
    let edge = if up {
        next
    } else {
        next.saturating_add(visible - 1)
    };
    (top, next, edge.min(count.saturating_sub(1)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn viewport(top: Position, rows: u64) -> Viewport {
        Viewport {
            top,
            rows,
            height: 600.0,
            row_height: 24.0,
        }
    }

    #[test]
    fn the_window_covers_partly_visible_rows() {
        let at = |row, fraction: f64| Position::at(row).advance(fraction, u64::MAX);
        assert_eq!(viewport(at(0, 0.0), 1000).window(), 0..26);
        assert_eq!(viewport(at(10, 0.5), 1000).window(), 10..37);
        assert_eq!(viewport(at(10, 0.5), 1000).offset(), 12.0);
        assert_eq!(viewport(at(998, 0.0), 1000).window(), 998..1000);
    }

    #[test]
    fn a_single_wheel_event_crosses_many_rows_and_stops_at_both_ends() {
        let rows = 146_362_316;
        let top = viewport(Position::at(0), rows).scrolled(2_400_000.0);
        assert_eq!(top, Position::at(100_000));
        let top = viewport(top, rows).scrolled(24.0);
        assert_eq!(top, Position::at(100_001));
        assert_eq!(viewport(top, rows).scrolled(-f32::MAX), Position::at(0));
        assert_eq!(
            viewport(top, rows).scrolled(f32::MAX),
            Position::at(rows - 1)
        );
        assert_eq!(viewport(top, rows).scrolled(f32::NAN), top);
    }

    #[test]
    fn navigation_and_wheel_keep_exact_rows_deep_in_a_listing() {
        let rows = 146_362_316;
        let top = viewport(Position::at(0), rows).reveal(140_000_000, Reveal::Top);
        assert_eq!(top, Position::at(140_000_000));
        let moved = viewport(top, rows).scrolled(1.0);
        assert!((moved.distance_from(top) - 1.0 / 24.0).abs() < 1e-9);
        assert_eq!(moved.row(), 140_000_000);
    }

    #[test]
    fn nearest_reveal_keeps_a_visible_row_still_even_near_the_end_of_the_address_space() {
        let rows = u64::MAX;
        let top = Position::at(rows - 50_000);
        let view = viewport(top, rows);
        assert_eq!(view.reveal(top.row() + 5, Reveal::Nearest), top);
        assert_eq!(
            view.reveal(top.row() - 1, Reveal::Nearest),
            Position::at(top.row() - 1)
        );
        assert_eq!(
            view.reveal(top.row() + 30, Reveal::Nearest),
            Position::at(top.row() + 6)
        );
        // A row already in view needs no scroll, even at a taller row height.
        let zoomed = Viewport {
            row_height: 36.0,
            ..view
        };
        assert_eq!(zoomed.reveal(top.row() + 5, Reveal::Nearest), top);
    }

    #[test]
    fn rows_are_hit_where_they_are_drawn() {
        let view = viewport(Position::at(10).advance(0.5, 1000), 1000);
        assert_eq!(view.row_at(0.0), Some(10));
        assert_eq!(view.row_at(11.9), Some(10));
        assert_eq!(view.row_at(12.0), Some(11));
        assert_eq!(view.row_at(-1.0), None);
        assert_eq!(view.y_of(11), Some(12.0));
    }

    /// Returns zgui's snapping of an edge, rounded to the nearest device pixel.
    fn laid_out(logical: f32, scale: f32) -> f32 {
        (logical * scale).round() / scale
    }

    #[test]
    fn row_heights_match_the_device_pixel_layout() {
        for scale in [1.0, 1.25, 1.5, 1.75, 2.0, 2.25] {
            let mut zoom = 0.6f32;
            while zoom <= 3.0 {
                let height = row_height(zoom, scale);
                assert_eq!(laid_out(height, scale), height, "{zoom} @ {scale}");
                let device = height * scale;
                assert!((device - device.round()).abs() < 1e-3, "{zoom} @ {scale}");
                // A thousand rows deep, the snapped edge still matches the unsnapped position.
                let deep = height * 1000.0;
                assert!(
                    (laid_out(deep, scale) - deep).abs() < 1e-2,
                    "{zoom} @ {scale}"
                );
                zoom += 0.01;
            }
        }
        // At a 125 % display and 120 % zoom, a row is 36 device pixels, which is 28.8 CSS pixels
        // and not 29.
        assert!((row_height(1.2, 1.25) - 28.8).abs() < 1e-4);
        assert_eq!(row_height(1.2, 1.0), 29.0);
    }

    #[test]
    fn drag_scroll_moves_in_the_drag_direction_and_stops_at_edges() {
        assert_eq!(drag_rows(5_000, 20, 10_000, true), (5_000, 4_999, 4_999));
        assert_eq!(drag_rows(5_000, 20, 10_000, false), (5_000, 5_001, 5_020));
        assert_eq!(drag_rows(0, 10, 100, true), (0, 0, 0));
        assert_eq!(drag_rows(90, 10, 100, false), (90, 90, 99));
        assert_eq!(drag_rows(95, 10, 100, false), (95, 95, 99));
    }
}
