//! Fixed-size overview of a function graph.
//!
//! Kirin scales the graph's block rectangles into a fixed-size overview.

use super::Node;

/// Width of the overview in pixels.
pub const WIDTH: usize = 136;

/// Height of the overview in pixels.
pub const HEIGHT: usize = 72;

/// Maximum number of blocks kept as exact rectangles.
///
/// A graph with more blocks than this is rasterized instead.
const EXACT_LIMIT: usize = 512;

/// Rectangle in overview coordinates.
#[derive(Clone, Copy, Debug)]
pub struct Rect {
    /// Top-left corner.
    pub origin: [f32; 2],

    /// Width and height, each at least one pixel.
    pub size: [f32; 2],
}

impl Rect {
    /// Returns the overview rectangle for `node` at `scale`.
    pub fn node(node: &Node, scale: f32) -> Self {
        Self::box_at(node.origin, node.size, scale)
    }

    /// Returns the overview rectangle for a box at `origin` with `size` at `scale`.
    pub fn box_at(origin: [f32; 2], size: [f32; 2], scale: f32) -> Self {
        Self {
            origin: origin.map(|v| v * scale),
            size: size.map(|v| (v * scale).max(1.)),
        }
    }
}

/// Returns the overview rectangles for `nodes`, scaled to fit a drawing of `size`.
pub(super) fn build(nodes: &[Node], size: [f32; 2]) -> Vec<Rect> {
    build_rects(nodes.iter().map(|node| (node.origin, node.size)), size)
}

/// Returns the overview rectangles for `(origin, size)` boxes, scaled to fit a drawing of `size`.
pub fn build_rects(
    boxes: impl ExactSizeIterator<Item = ([f32; 2], [f32; 2])>,
    size: [f32; 2],
) -> Vec<Rect> {
    let scale = (WIDTH as f32 / size[0]).min(HEIGHT as f32 / size[1]);
    let count = boxes.len();
    let rects = boxes.map(|(origin, box_size)| Rect::box_at(origin, box_size, scale));
    if count <= EXACT_LIMIT {
        return rects.collect();
    }
    raster(rects)
}

/// Rasterizes `rects` into one-pixel-high runs of the overview pixels they cover.
fn raster(rects: impl Iterator<Item = Rect>) -> Vec<Rect> {
    // Each block costs four updates, whatever its size. The covered pixels of each row then
    // come from prefix sums, so overlapping blocks add no painting work.
    let stride = WIDTH + 1;
    let mut coverage = vec![0i64; stride * (HEIGHT + 1)];

    for rect in rects {
        let x0 = rect.origin[0].floor().clamp(0., WIDTH as f32) as usize;
        let y0 = rect.origin[1].floor().clamp(0., HEIGHT as f32) as usize;
        let x1 = (rect.origin[0] + rect.size[0])
            .ceil()
            .clamp(0., WIDTH as f32) as usize;
        let y1 = (rect.origin[1] + rect.size[1])
            .ceil()
            .clamp(0., HEIGHT as f32) as usize;
        if x0 >= x1 || y0 >= y1 {
            continue;
        }
        coverage[y0 * stride + x0] += 1;
        coverage[y0 * stride + x1] -= 1;
        coverage[y1 * stride + x0] -= 1;
        coverage[y1 * stride + x1] += 1;
    }

    let mut drawing = Vec::new();

    for y in 0..HEIGHT {
        let mut horizontal = 0;
        let mut start = None;

        for x in 0..=WIDTH {
            horizontal += coverage[y * stride + x];
            let value = horizontal
                + if y > 0 {
                    coverage[(y - 1) * stride + x]
                } else {
                    0
                };
            coverage[y * stride + x] = value;
            if x < WIDTH && value > 0 {
                start.get_or_insert(x);
            } else if let Some(start) = start.take() {
                drawing.push(Rect {
                    origin: [start as f32, y as f32],
                    size: [(x - start) as f32, 1.],
                });
            }
        }
    }

    drawing
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn occupancy_preserves_gaps_and_clips_boundary_rectangles() {
        let rects = [
            Rect {
                origin: [2.2, 3.5],
                size: [3., 2.],
            },
            Rect {
                origin: [4., 4.],
                size: [5., 2.],
            },
            Rect {
                origin: [12., 3.],
                size: [1., 3.],
            },
            Rect {
                origin: [135.5, 71.5],
                size: [10., 10.],
            },
        ];
        let drawing = raster(rects.into_iter());

        for y in 0..HEIGHT {
            for x in 0..WIDTH {
                let expected = rects.iter().any(|r| {
                    x as f32 >= r.origin[0].floor()
                        && (x as f32) < (r.origin[0] + r.size[0]).ceil()
                        && y as f32 >= r.origin[1].floor()
                        && (y as f32) < (r.origin[1] + r.size[1]).ceil()
                });
                let count = drawing
                    .iter()
                    .filter(|r| {
                        x as f32 >= r.origin[0]
                            && (x as f32) < r.origin[0] + r.size[0]
                            && y as f32 == r.origin[1]
                    })
                    .count();
                assert_eq!(count, usize::from(expected), "pixel {x}, {y}");
            }
        }
    }

    #[test]
    fn repeated_blocks_have_bounded_paint_cost() {
        let rect = Rect {
            origin: [10., 10.],
            size: [40., 30.],
        };
        let drawing = raster(std::iter::repeat_n(rect, 100_000));
        assert_eq!(drawing.len(), 30);
        assert!(drawing.iter().all(|r| r.size == [40., 1.]));
        assert!(raster(std::iter::empty()).is_empty());
    }
}
