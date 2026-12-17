//! Layout of branch arrows in the gutter to the left of the addresses.
//!
//! Only arrows that touch the visible rows are laid out, so the gutter costs no more than the rows
//! on screen. An arrow whose other end is off screen runs off the edge of the gutter.

use std::borrow::Borrow;
use std::ops::Range;

use kirin_app::program_view::linear::branch_arrows::{self, Arrow, Index, Segment};
use zgui::canvas::{Brush, ShapeBuilder};
use zgui::elements::kurbo::{BezPath, Rect, Shape as _};

use super::content::{RowData, Shape};

/// Number of arrow lanes in the gutter. Branches past the last lane share it.
pub const LANES: usize = 6;
/// Distance between two arrow lanes in CSS pixels at 100% zoom.
pub const LANE: f32 = 11.0;
/// Width of the gutter in CSS pixels at 100% zoom.
pub const WIDTH: f32 = LANES as f32 * LANE + 18.0;
/// Minimum listing width (in CSS pixels) required to show the gutter at any zoom.
pub const MIN_LISTING_WIDTH: f32 = 420.0;

/// Piece of one arrow in one row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piece {
    /// Position of the row among the visible rows.
    pub slot: usize,
    pub arrow: Arrow,
    pub segment: Segment,
    /// If true, the arrow starts or ends at the cursor.
    pub active: bool,
}

/// Returns the arrow pieces crossing `rows`, ordered by row.
pub fn pieces<R: Borrow<RowData>>(index: &Index, rows: &[R], cursor: u64) -> Vec<Piece> {
    // Expanded rows can overlap their child rows, so the last row alone does not bound every
    // visible byte. Bounding by the last row would let compaction hide the end of a parent.
    let rows: Vec<&RowData> = rows.iter().map(Borrow::borrow).collect();
    let bounds = rows
        .iter()
        .filter(|row| row.shape != Shape::Blank)
        .map(|row| {
            (
                row.address,
                row.address.saturating_add(row.byte_count.saturating_sub(1)),
            )
        })
        .reduce(|(low, high), (start, end)| (low.min(start), high.max(end)));
    let Some((low, high)) = bounds else {
        return Vec::new();
    };
    let mut arrows = branch_arrows::layout(index.crossing(low, high), low, high, LANES);
    branch_arrows::compact_through(&mut arrows, low, high, cursor);
    let mut out = Vec::new();
    for (slot, row) in rows.iter().enumerate() {
        if row.shape == Shape::Blank {
            continue;
        }
        // Headings have the address of their first row but are drawn above it. An arrow that
        // reaches that address passes through the heading, so it must not also end there.
        let heading = matches!(
            row.shape,
            Shape::Function
                | Shape::Item { .. }
                | Shape::Label { .. }
                | Shape::Region { .. }
                | Shape::Gap { .. }
        );
        let start = out.len();
        for arrow in &arrows {
            let segment = if row.hide_address {
                let (low, high) = (arrow.branch.low(), arrow.branch.high());
                (low <= row.address && row.address < high).then_some(Segment::Through)
            } else {
                let end = row.address + row.byte_count;
                branch_arrows::segment(&arrow.branch, row.address, end, heading)
            };
            let Some(segment) = segment else {
                continue;
            };
            let active = arrow.branch.from == cursor || arrow.branch.to == cursor;
            // Branches past the last lane share that lane, so each line is painted once per row.
            let same_line = |other: &Piece| {
                matches!(other.segment, Segment::Through)
                    && other.arrow.lane == arrow.lane
                    && other.arrow.branch.conditional == arrow.branch.conditional
                    && other.arrow.branch.backward() == arrow.branch.backward()
                    && other.active == active
            };
            if matches!(segment, Segment::Through) && out[start..].iter().any(same_line) {
                continue;
            }
            out.push(Piece {
                slot,
                arrow: *arrow,
                segment,
                active,
            });
        }
    }
    out
}

/// Returns the destination of a press on the gutter beside the row in `slot`.
///
/// Pressing beside a branch follows its arrow to the target, and pressing beside a target goes back
/// to the branch.
pub fn target(pieces: &[Piece], slot: usize) -> Option<u64> {
    let row = || pieces.iter().filter(move |p| p.slot == slot);
    row()
        .find_map(|p| matches!(p.segment, Segment::From { .. }).then_some(p.arrow.branch.to))
        .or_else(|| {
            row().find_map(|p| {
                matches!(p.segment, Segment::To { .. }).then_some(p.arrow.branch.from)
            })
        })
}

/// Color tone used to draw a piece.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Forward,
    Backward,
    Active,
}

impl Tone {
    /// Returns the tone used to draw `piece`.
    ///
    /// An active piece is drawn in the active tone, and a branch that jumps backward in the
    /// backward tone.
    pub fn of(piece: &Piece) -> Self {
        if piece.active {
            Self::Active
        } else if piece.arrow.branch.backward() {
            Self::Backward
        } else {
            Self::Forward
        }
    }
}

/// Listing geometry used by `outline` to draw pieces.
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    /// Zoom of the listing.
    pub zoom: f32,
    /// Device pixels per CSS pixel.
    pub scale: f32,
    pub row_height: f32,
    /// Top of the first visible row in CSS pixels, measured from the top of the canvas.
    ///
    /// The value is negative when the row is partly scrolled out of view.
    pub first_top: f32,
    pub first_row: u64,
    /// Width of the gutter in CSS pixels.
    pub width: f32,
}

/// Returns the outline of every piece with `tone` as device-pixel-snapped rectangles.
///
/// Snapping makes lines crisp and identical from row to row.
pub fn outline(pieces: &[Piece], tone: Tone, frame: Frame) -> BezPath {
    let snap = |value: f32| (value * frame.scale).round() / frame.scale;
    let pixel = 1.0 / frame.scale;
    let zoom = frame.zoom;
    let right = snap(frame.width - 4.0 * zoom);
    let dash = (3.0 * zoom).max(2.0);
    let gap = (2.0 * zoom).max(2.0);
    let mut path = BezPath::new();
    let mut rect = |x: f32, y: f32, w: f32, h: f32| {
        if w > 0.0 && h > 0.0 {
            path.extend(
                Rect::new(
                    f64::from(x),
                    f64::from(y),
                    f64::from(x + w),
                    f64::from(y + h),
                )
                .path_elements(0.1),
            );
        }
    };
    for piece in pieces.iter().filter(|p| Tone::of(p) == tone) {
        let row_top = frame.first_top + piece.slot as f32 * frame.row_height;
        let top = snap(row_top);
        let bottom = snap(row_top + frame.row_height);
        let middle = snap(row_top + frame.row_height / 2.0);
        let width = snap(if piece.active { 2.0 } else { 1.0 }).max(pixel);
        let x = snap(right - (10.0 + piece.arrow.lane as f32 * LANE) * zoom);
        // Align dashes to the listing grid so that they stay continuous across rows.
        let phase = ((frame.first_row % 1024) as f32 + piece.slot as f32) * frame.row_height;
        let vertical = |from: f32, to: f32, rect: &mut dyn FnMut(f32, f32, f32, f32)| {
            let (from, to) = (from.min(to), from.max(to));
            if !piece.arrow.branch.conditional {
                return rect(x, from, width, to - from);
            }
            let period = dash + gap;
            let base = phase - top;
            let mut y = from - (from + base).rem_euclid(period);
            while y < to {
                let start = snap(y.max(from));
                let end = snap((y + dash).min(to));
                rect(x, start, width, end - start);
                y += period;
            }
        };
        match piece.segment {
            Segment::Through => vertical(top, bottom, &mut rect),
            Segment::From { down } => {
                rect(x, middle, right - x, width);
                vertical(middle, if down { bottom } else { top }, &mut rect);
            }
            Segment::To { from_above } => {
                vertical(
                    if from_above { top } else { middle },
                    if from_above { middle + width } else { bottom },
                    &mut rect,
                );
                rect(x, middle, right - x - pixel, width);
                // The arrowhead is a triangle of pixel columns that points right.
                let half = snap((3.0 * zoom).max(2.5));
                let columns = (half * 1.4 * frame.scale).round().max(2.0) as i32;
                for column in 0..columns {
                    let t = column as f32 / columns as f32;
                    let h = snap(half * (1.0 - t)).max(pixel);
                    let cx = right - (columns - column) as f32 * pixel + pixel;
                    rect(cx, middle + width / 2.0 - h, pixel, h * 2.0);
                }
            }
        }
    }
    path
}

/// Adds `path` to `scene`, filled in the color that the canvas inherits.
pub fn paint(scene: &mut zgui::canvas::CanvasScene, path: BezPath) {
    if path.elements().is_empty() {
        return;
    }
    scene.push(
        ShapeBuilder::new(path)
            .fill(Brush::Inherited { alpha: 1.0 })
            .build(),
    );
}

/// Returns the slot of `row` within `range`, or `None` if `row` is outside it.
pub fn slot_of(range: &Range<u64>, row: u64) -> Option<usize> {
    range.contains(&row).then(|| (row - range.start) as usize)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kirin_app::program_view::linear::branch_arrows::Branch;

    fn piece(slot: usize, from: u64, to: u64, segment: Segment) -> Piece {
        Piece {
            slot,
            arrow: Arrow {
                branch: Branch {
                    from,
                    to,
                    conditional: false,
                },
                lane: 0,
            },
            segment,
            active: false,
        }
    }

    #[test]
    fn a_press_on_a_branch_follows_it_and_on_a_target_goes_back() {
        let pieces = [
            piece(0, 0x10, 0x30, Segment::From { down: true }),
            piece(1, 0x10, 0x30, Segment::Through),
            piece(2, 0x10, 0x30, Segment::To { from_above: true }),
        ];
        assert_eq!(target(&pieces, 0), Some(0x30));
        assert_eq!(target(&pieces, 1), None);
        assert_eq!(target(&pieces, 2), Some(0x10));
    }

    #[test]
    fn outlines_hold_only_their_tone() {
        let frame = Frame {
            zoom: 1.0,
            scale: 1.0,
            row_height: 24.0,
            first_top: 0.0,
            first_row: 0,
            width: WIDTH,
        };
        let pieces = [piece(0, 0x10, 0x30, Segment::From { down: true })];
        assert!(!outline(&pieces, Tone::Forward, frame).elements().is_empty());
        assert!(
            outline(&pieces, Tone::Backward, frame)
                .elements()
                .is_empty()
        );
    }
}
