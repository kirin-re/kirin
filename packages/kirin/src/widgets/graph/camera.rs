//! Graph camera and values derived from it.
//!
//! The graph camera consists of the layout point at the center of the surface and the zoom level.
//!
//! This module also computes derived camera geometry: device-pixel snapping, fitting the graph
//! into the view, and placing the overview.

use kirin_app::navigation::Navigation;
use kirin_app::program_view::graph::{fit_size, overview};

/// Smallest zoom that the graph allows.
pub const MIN_SCALE: f32 = 0.01;
/// Largest zoom that the graph allows.
pub const MAX_SCALE: f32 = 3.0;
/// Minimum zoom for detailed blocks; below this, blocks render as rectangles with text bars.
pub const DETAIL_SCALE: f32 = 0.3;
/// Minimum zoom where block text bars are drawn; below this, blocks render without text bars.
pub const TEXT_BAR_SCALE: f32 = 0.1;
/// Minimum zoom where edge labels are shown.
pub const LABEL_SCALE: f32 = 0.55;
/// Width of one monospace character at 14 pixels, in layout units.
pub const CHARACTER_WIDTH: f32 = 8.5;
/// Height of the overview header in pixels.
pub const OVERVIEW_HEADER: f32 = 24.;
/// Size of the overview in pixels, including its padding and header.
pub const OVERVIEW_SIZE: [f32; 2] = [
    overview::WIDTH as f32 + 16.,
    overview::HEIGHT as f32 + 16. + OVERVIEW_HEADER,
];

/// Position and zoom that the graph surface shows.
///
/// The program view stores each camera in the viewport of its navigation history and session
/// (`navigation::Viewport::{graph_center, graph_scale, graph_function}`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    /// Layout point at the center of the surface.
    pub center: [f32; 2],
    /// Zoom in world pixels per layout unit. A saved session can contain a value outside the
    /// limits, so read it through [`Camera::zoom`].
    pub scale: f32,
    /// Function this camera was last used on. Entering a different function's graph fits it to the
    /// view.
    pub function: Option<u64>,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            center: [0., 0.],
            scale: 1.,
            function: None,
        }
    }
}

impl Camera {
    /// Returns the camera stored in the current entry of `navigation`.
    pub fn of(navigation: &Navigation) -> Self {
        let viewport = &navigation.current.viewport;
        Self {
            center: viewport.graph_center,
            scale: viewport.graph_scale,
            function: viewport.graph_function,
        }
    }

    /// Returns the zoom within the limits.
    ///
    /// A zoom that is not finite (e.g. one restored from a session) returns 1.
    pub fn zoom(&self) -> f32 {
        if self.scale.is_finite() {
            self.scale.clamp(MIN_SCALE, MAX_SCALE)
        } else {
            1.
        }
    }

    /// Returns the layout point under `local`, which is a point on a surface of `size`.
    ///
    /// Both are in CSS pixels, and `local` is measured from the top-left corner of the surface.
    pub fn unproject(&self, local: [f32; 2], size: [f32; 2]) -> [f32; 2] {
        let scale = self.zoom();
        std::array::from_fn(|axis| (local[axis] - size[axis] / 2.) / scale + self.center[axis])
    }

    /// Returns this camera zoomed by `factor` with the layout point under `local` kept in place.
    ///
    /// The zoom remains within the limits.
    pub fn zoomed_at(self, factor: f32, local: [f32; 2], size: [f32; 2]) -> Self {
        let previous = self.zoom();
        let scale = (previous * factor).clamp(MIN_SCALE, MAX_SCALE);
        let center = std::array::from_fn(|axis| {
            self.center[axis] + (local[axis] - size[axis] / 2.) * (1. / previous - 1. / scale)
        });
        Self {
            center,
            scale,
            ..self
        }
    }

    /// Returns this camera moved by `delta` screen pixels.
    ///
    /// Pass the negated movement of the pointer so that the content follows the pointer.
    pub fn panned(self, delta: [f32; 2]) -> Self {
        let scale = self.zoom();
        Self {
            center: [
                self.center[0] + delta[0] / scale,
                self.center[1] + delta[1] / scale,
            ],
            ..self
        }
    }

    /// Returns the top-left corner of the surface in world pixels, on whole device pixels.
    ///
    /// World pixels are layout coordinates times the zoom.
    pub fn corner(&self, size: [f32; 2], device: f32) -> [f32; 2] {
        let scale = self.zoom();
        std::array::from_fn(|axis| {
            snap_to_device(self.center[axis] * scale - size[axis] / 2., device)
        })
    }
}

/// Snaps `value` to a whole number of device pixels, rounding halves toward zero.
pub fn snap_to_device(value: f32, device: f32) -> f32 {
    ((value * device).abs() - 0.5).ceil().copysign(value) / device
}

/// Returns the overview's top-left corner in a surface of `size`.
///
/// Uses the position where the overview was dragged, or the bottom-right corner if it has not
/// been dragged. Leaves an 8-pixel margin from the surface edges.
pub fn overview_position(dragged: Option<[f32; 2]>, size: [f32; 2]) -> [f32; 2] {
    let position = dragged.unwrap_or([
        size[0] - OVERVIEW_SIZE[0] - 12.,
        size[1] - OVERVIEW_SIZE[1] - 12.,
    ]);
    [
        position[0].clamp(8., (size[0] - OVERVIEW_SIZE[0] - 8.).max(8.)),
        position[1].clamp(8., (size[1] - OVERVIEW_SIZE[1] - 8.).max(8.)),
    ]
}

/// Returns the number of overview pixels per layout unit for a graph of `graph_size`.
pub fn overview_scale(graph_size: [f32; 2]) -> f32 {
    ((OVERVIEW_SIZE[0] - 16.) / graph_size[0])
        .min((OVERVIEW_SIZE[1] - OVERVIEW_HEADER - 16.) / graph_size[1])
}

/// Returns the center and zoom that fit a graph of `graph_size` in a surface of `size`.
///
/// If the overview at `overview` covers the fitted graph, fits the graph into the free area on
/// one side of the overview instead, choosing whichever side (left, right, above, or below)
/// allows the largest zoom.
pub fn fit(graph_size: [f32; 2], size: [f32; 2], overview: Option<[f32; 2]>) -> ([f32; 2], f32) {
    let whole = fit_size(graph_size, size, [0., 0., size[0], size[1]]);
    let Some([x, y]) = overview else {
        return whole;
    };
    let [right, bottom] = [x + OVERVIEW_SIZE[0], y + OVERVIEW_SIZE[1]];
    let covers = |(center, scale): ([f32; 2], f32)| {
        let left = (0. - center[0]) * scale + size[0] / 2.;
        let top = (0. - center[1]) * scale + size[1] / 2.;
        let (width, height) = (graph_size[0] * scale, graph_size[1] * scale);
        left < right && x < left + width && top < bottom && y < top + height
    };
    if !covers(whole) {
        return whole;
    }
    [
        [0., 0., x, size[1]],
        [right, 0., size[0] - right, size[1]],
        [0., 0., size[0], y],
        [0., bottom, size[0], size[1] - bottom],
    ]
    .into_iter()
    .filter(|area| area[2] > 0. && area[3] > 0.)
    .map(|area| fit_size(graph_size, size, area))
    .max_by(|a, b| a.1.total_cmp(&b.1))
    .unwrap_or(whole)
}

/// Area in world pixels, given as `[left, top, right, bottom]`.
pub type Area = [f32; 4];

/// Returns `area` grown on every side by `fraction` of its size.
pub fn grown(area: Area, fraction: f32) -> Area {
    let (dx, dy) = (
        (area[2] - area[0]) * fraction,
        (area[3] - area[1]) * fraction,
    );
    [area[0] - dx, area[1] - dy, area[2] + dx, area[3] + dy]
}

fn contains(outer: Area, inner: Area) -> bool {
    outer[0] <= inner[0] && outer[1] <= inner[1] && outer[2] >= inner[2] && outer[3] >= inner[3]
}

/// Returns the area to build while `visible` is shown.
///
/// Returns `previous` while it still contains `visible` with a margin of `keep` screens on every
/// side. Otherwise, returns `visible` grown by `grow` screens and snapped to device pixels.
/// Building ahead lets a pan move what was already built without building again.
pub fn held(previous: Option<Area>, visible: Area, grow: f32, keep: f32, device: f32) -> Area {
    if let Some(previous) = previous
        && contains(previous, grown(visible, keep))
    {
        return previous;
    }
    grown(visible, grow).map(|v| snap_to_device(v, device))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kirin_app::program_view::graph::Graph;

    #[test]
    fn snapped_rows_tile_their_block() {
        for device in [1., 1.25, 1.5, 2.] {
            for scale in [0.15, 0.37, 0.8, 1., 1.33, 2.71, 3.] {
                let top = snap_to_device(103.37, device);
                let mut edge = top;
                for row in 1..=40 {
                    let next = snap_to_device(103.37 + 24. * row as f32 * scale, device);
                    assert!(next >= edge);
                    // The edges are whole device pixels so that layout keeps them as they are.
                    let pixels = (next - edge) * device;
                    assert!((pixels - pixels.round()).abs() < 1e-2, "{scale} @ {device}");
                    edge = next;
                }
                let bottom = snap_to_device(103.37 + 24. * 40. * scale, device);
                assert!((edge - bottom).abs() < 1e-3, "rows end at the block's edge");
            }
        }
    }

    #[test]
    fn zooming_keeps_the_point_under_the_pointer_still() {
        let size = [800., 600.];
        let camera = Camera {
            center: [500., 300.],
            scale: 1.,
            function: None,
        };
        let pointer = [620., 140.];
        let before = camera.unproject(pointer, size);
        let zoomed = camera.zoomed_at(1.7, pointer, size);
        let after = zoomed.unproject(pointer, size);
        assert!((before[0] - after[0]).abs() < 1e-3 && (before[1] - after[1]).abs() < 1e-3);
        assert_eq!(zoomed.scale, 1.7);
        assert_eq!(camera.zoomed_at(100., pointer, size).scale, MAX_SCALE);
        assert_eq!(camera.panned([50., -20.]).center, [550., 280.]);
        let wild = Camera {
            scale: f32::NAN,
            ..camera
        };
        assert_eq!(wild.zoom(), 1.);
    }

    #[test]
    fn the_overview_stays_inside_the_surface() {
        let size = [800., 600.];
        let corner = overview_position(None, size);
        assert_eq!(
            corner,
            [800. - OVERVIEW_SIZE[0] - 12., 600. - OVERVIEW_SIZE[1] - 12.]
        );
        assert_eq!(
            overview_position(Some([-50., 9000.]), size),
            [8., 600. - OVERVIEW_SIZE[1] - 8.]
        );
        assert_eq!(overview_position(None, [10., 10.]), [8., 8.]);
    }

    #[test]
    fn fitting_avoids_the_overview() {
        let program = kirin_core::program::sample();
        let graph = Graph::layout(&program, &program.functions[0]);
        let size = [400., 300.];
        let whole = graph.fit(size);
        assert_eq!(fit(graph.size, size, None), whole);
        let corner = overview_position(None, size);
        let (center, scale) = fit(graph.size, size, Some(corner));
        let left = -center[0] * scale + size[0] / 2.;
        let top = -center[1] * scale + size[1] / 2.;
        let (right, bottom) = (left + graph.size[0] * scale, top + graph.size[1] * scale);
        let clear = right <= corner[0] + 0.01
            || bottom <= corner[1] + 0.01
            || left >= corner[0] + OVERVIEW_SIZE[0] - 0.01
            || top >= corner[1] + OVERVIEW_SIZE[1] - 0.01;
        assert!(clear || (center, scale) == whole);
    }

    #[test]
    fn built_areas_are_kept_until_the_view_nears_their_edge() {
        let visible = [0., 0., 100., 100.];
        let first = held(None, visible, 1., 0.25, 1.);
        assert_eq!(first, [-100., -100., 200., 200.]);
        assert_eq!(
            held(Some(first), [60., 0., 160., 100.], 1., 0.25, 1.),
            first
        );
        let moved = held(Some(first), [90., 0., 190., 100.], 1., 0.25, 1.);
        assert_eq!(moved, [-10., -100., 290., 200.]);
    }
}
