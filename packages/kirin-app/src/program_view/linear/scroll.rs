//! Scroll position of a virtualized listing.
//!
//! A virtualized listing lays out only a window of rows around the scroll position.
//!
//! Row numbers are kept as exact `u64` values, because adjacent rows near the end of a 64-bit
//! address space cannot be told apart as `f64` values. Only the offsets inside a [`Window`] are
//! converted to pixels.

/// Scroll position in a listing. It consists of the top row and how much of that row is above
/// the viewport, as a fraction.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Position {
    row: u64,
    fraction: f64,
}

impl Position {
    /// Returns the position with `row` at the top and no fraction scrolled.
    pub fn at(row: u64) -> Self {
        Self { row, fraction: 0. }
    }

    /// Returns the top row.
    pub fn row(self) -> u64 {
        self.row
    }

    /// Returns the fraction of the top row above the viewport, in `0.0..1.0`.
    pub fn fraction(self) -> f64 {
        self.fraction
    }

    /// Returns the position moved by `delta` rows. The result is clamped to the first and last top
    /// row.
    ///
    /// `rows` is the number of rows, including any trailing blank rows that the caller adds.
    pub fn advance(self, delta: f64, rows: u64) -> Self {
        if rows == 0 {
            return Self::default();
        }

        let row = self.row.min(rows - 1);
        if !delta.is_finite() {
            return Self { row, ..self };
        }

        let offset = self.fraction + delta;
        let whole = offset.floor();
        let shifted = i128::from(row).saturating_add(whole as i128);
        if shifted < 0 {
            return Self::default();
        }

        if shifted >= i128::from(rows) {
            return Self::at(rows - 1);
        }

        Self {
            row: shifted as u64,
            fraction: offset - whole,
        }
    }

    /// Returns the signed distance in rows from `other`.
    ///
    /// The integer rows are subtracted first. The distance between nearby positions is then exact,
    /// even at the end of the address space.
    pub fn distance_from(self, other: Self) -> f64 {
        (i128::from(self.row) - i128::from(other.row)) as f64 + (self.fraction - other.fraction)
    }
}

/// Bounded segment of a listing, laid out in local coordinates.
///
/// The segment contains the global rows from `origin` to `origin + len`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Window {
    origin: u64,
    len: usize,
}

impl Window {
    /// Maximum number of rows in a window.
    pub const CAPACITY: u64 = 8192;
    /// Distance in rows from a window edge at which the window is recentered.
    const MARGIN: u64 = Self::CAPACITY / 4;

    /// Returns the global row of the first window row.
    pub fn origin(self) -> u64 {
        self.origin
    }

    /// Returns the number of rows in the window.
    pub fn len(self) -> usize {
        self.len
    }

    /// Returns `true` if the window contains no rows.
    pub fn is_empty(self) -> bool {
        self.len == 0
    }

    /// Recenters the window on `top` once the viewport approaches either edge.
    ///
    /// Returns `true` if the origin or the length changed. The caller must then translate its
    /// local scroll offset and cached selection bounds before laying out another frame.
    pub fn rebase(&mut self, top: Position, rows: u64) -> bool {
        let len = rows.min(Self::CAPACITY) as usize;
        let top = top.row.min(rows.saturating_sub(1));
        let last_origin = rows.saturating_sub(Self::CAPACITY);
        let local = top.checked_sub(self.origin);
        let keep = self.len == len
            && self.origin <= last_origin
            && local.is_some_and(|local| {
                (self.origin == 0 || local >= Self::MARGIN)
                    && (self.origin == last_origin || local < Self::CAPACITY - Self::MARGIN)
            });

        if keep {
            return false;
        }

        let next = Self {
            origin: top.saturating_sub(Self::CAPACITY / 2).min(last_origin),
            len,
        };
        let changed = *self != next;

        *self = next;

        changed
    }

    /// Returns the global row of the `local` window row, or `None` if `local` is outside the
    /// window.
    pub fn global(self, local: usize) -> Option<u64> {
        (local < self.len).then(|| self.origin + local as u64)
    }

    /// Returns the window row of the `global` row, or `None` if `global` is outside the window.
    pub fn local(self, global: u64) -> Option<usize> {
        global
            .checked_sub(self.origin)
            .filter(|&local| local < self.len as u64)
            .map(|local| local as usize)
    }

    /// Returns the pixel offset of `position` from the top of this window of rows.
    ///
    /// Only the row offset inside the window is converted to a float. The window has at most
    /// `CAPACITY` rows so that offset is small enough for the float to be precise.
    ///
    /// # Returns
    ///
    /// Returns `None` if the position is outside this window or the geometry is invalid.
    pub fn pixels(self, position: Position, row_height: f32) -> Option<f32> {
        if !row_height.is_finite() || row_height <= 0. {
            return None;
        }
        let local = self.local(position.row)?;
        let pixels = ((local as f64 + position.fraction) * f64::from(row_height)) as f32;
        pixels.is_finite().then_some(pixels)
    }

    /// Returns the exact global position at `pixels` from the top of this window of rows.
    ///
    /// # Returns
    ///
    /// - `None` if the window is empty, if `pixels` is not finite, or if `row_height` is not a
    ///   finite number above zero.
    /// - The first row, for offsets above the window.
    /// - The last row with no fraction, for offsets past the last row.
    pub fn position(self, pixels: f32, row_height: f32) -> Option<Position> {
        if self.is_empty() || !pixels.is_finite() || !row_height.is_finite() || row_height <= 0. {
            return None;
        }
        let offset = (f64::from(pixels) / f64::from(row_height)).max(0.);
        let local = (offset.floor() as usize).min(self.len - 1);
        Some(Position {
            row: self.global(local)?,
            fraction: if offset < self.len as f64 {
                offset.fract()
            } else {
                0.
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_pixel_scroll_survives_at_boot_scale_and_u64_limit() {
        for rows in [146_362_316, u64::MAX] {
            for row in [0, rows / 2, rows - 100] {
                let top = Position::at(row);
                let mut window = Window::default();
                window.rebase(top, rows);

                for height in [12., 24., 72.] {
                    let pixels = window.pixels(top, height).unwrap();
                    let moved = window.position(pixels + 1., height).unwrap();
                    assert!((moved.distance_from(top) - 1. / f64::from(height)).abs() < 1e-9);
                }
            }
        }
    }

    #[test]
    fn rebasing_preserves_fraction_and_global_row() {
        let rows = u64::MAX;
        let mut top = Position::at(rows - 100_000).advance(0.25, rows);
        let mut window = Window::default();
        window.rebase(top, rows);
        let mut rebases = 0;

        for _ in 0..20_000 {
            top = top.advance(1., rows);
            rebases += usize::from(window.rebase(top, rows));
            let pixels = window.pixels(top, 24.).unwrap();
            assert_eq!(window.position(pixels, 24.), Some(top));
        }
        assert!(rebases > 1 && rebases < 20);
    }

    #[test]
    fn clamps_movement_without_unsigned_wraparound() {
        assert_eq!(Position::at(0).advance(-0.25, 100), Position::at(0));
        assert_eq!(
            Position::at(u64::MAX - 2).advance(4., u64::MAX),
            Position::at(u64::MAX - 1)
        );
        let top = Position::at(u64::MAX - 10).advance(-0.25, u64::MAX);
        assert_eq!(top.row(), u64::MAX - 11);
        assert_eq!(top.fraction(), 0.75);
        assert_eq!(top.advance(0.25, u64::MAX), Position::at(u64::MAX - 10));
        assert_eq!(top.advance(1., 0), Position::default());
        assert_eq!(top.advance(f64::NAN, u64::MAX), top);
    }

    #[test]
    fn empty_short_and_shrinking_lists_keep_window_in_bounds() {
        let mut window = Window::default();
        assert!(!window.rebase(Position::default(), 0));
        assert_eq!(window.global(0), None);
        assert_eq!(window.position(0., 24.), None);
        window.rebase(Position::at(u64::MAX - 1), u64::MAX);
        assert_eq!(window.global(window.len() - 1), Some(u64::MAX - 1));
        window.rebase(Position::at(99), 100);
        assert_eq!(window.origin(), 0);
        assert_eq!(window.len(), 100);
        assert_eq!(window.local(100), None);
        assert_eq!(window.global(100), None);
        assert_eq!(window.pixels(Position::at(0), 0.), None);
        assert_eq!(window.position(f32::NAN, 24.), None);
        assert_eq!(window.position(1e9, 24.), Some(Position::at(99)));
    }

    #[test]
    fn arbitrary_jumps_and_scale_changes_preserve_row_identity() {
        let mut seed = 0x1234_5678_9abc_def0u64;
        let mut window = Window::default();

        for _ in 0..10_000 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            let rows = seed.max(1);
            let row = seed.rotate_left(29) % rows;
            let top = Position::at(row).advance(0.5, rows);
            window.rebase(top, rows);
            assert!(window.len() <= Window::CAPACITY as usize);
            assert!(window.global(window.len() - 1).unwrap() < rows);

            for height in [12., 24., 36., 72.] {
                assert_eq!(
                    window.position(window.pixels(top, height).unwrap(), height),
                    Some(top)
                );
            }
        }
    }
}
