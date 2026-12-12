//! The camera over the graph.
//!
//! The camera holds the layout point shown at the centre of the surface and the zoom. This module
//! also works out what follows from them: snapping to device pixels, fitting the graph to the view,
//! and where the overview goes.

use kirin_app::navigation::Navigation;
use kirin_app::program_view::graph::{Graph, overview};

/// The zoom limits.
pub const MIN_SCALE: f32 = 0.05;
pub const MAX_SCALE: f32 = 3.0;
/// Zoom below which blocks are drawn as outlines, with their text as bars rather than text.
///
/// Text under about 4 pixels is unreadable, yet costs as much to build, lay out and shape as
/// readable text.
pub const DETAIL_SCALE: f32 = 0.3;
/// Zoom at which edges start showing their T and F labels. At lower zooms the labels would be
/// larger than the blocks.
pub const LABEL_SCALE: f32 = 0.55;
/// The layout's width of one character of monospace text at 14 pixels.
pub const CHARACTER_WIDTH: f32 = 8.5;
/// The overview's header, and its whole size.
pub const OVERVIEW_HEADER: f32 = 24.;
pub const OVERVIEW_SIZE: [f32; 2] = [
    overview::WIDTH as f32 + 16.,
    overview::HEIGHT as f32 + 16. + OVERVIEW_HEADER,
];

/// The position and zoom the graph surface shows.
///
/// The program view keeps it in its navigation history and the session
/// (`navigation::Viewport::{graph_center, graph_scale, graph_function}`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    /// The layout point at the surface's centre.
    pub center: [f32; 2],
    pub scale: f32,
    /// The function this camera was last used on: entering Graph on another one fits it.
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
    /// Returns the camera that a navigation entry holds.
    pub fn of(navigation: &Navigation) -> Self {
        let viewport = &navigation.current.viewport;
        Self {
            center: viewport.graph_center,
            scale: viewport.graph_scale,
            function: viewport.graph_function,
        }
    }

    /// Returns the zoom, held within its limits, since a saved session may hold any value.
    pub fn zoom(&self) -> f32 {
        if self.scale.is_finite() {
            self.scale.clamp(MIN_SCALE, MAX_SCALE)
        } else {
            1.
        }
    }

    /// Returns the layout point under `local`, a point of a surface of `size`.
    ///
    /// Both are in CSS pixels, and `local` is measured from the surface's top-left corner.
    pub fn unproject(&self, local: [f32; 2], size: [f32; 2]) -> [f32; 2] {
        let scale = self.zoom();
        std::array::from_fn(|axis| (local[axis] - size[axis] / 2.) / scale + self.center[axis])
    }

    /// Returns this camera scaled by `factor`, keeping the layout point under `local` still.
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
    /// The content follows the pointer when `delta` is the pointer's own movement negated.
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

    /// Returns the surface's top-left corner in world pixels, on whole device pixels.
    ///
    /// World pixels are layout coordinates times the zoom.
    pub fn corner(&self, size: [f32; 2], device: f32) -> [f32; 2] {
        let scale = self.zoom();
        std::array::from_fn(|axis| {
            snap_to_device(self.center[axis] * scale - size[axis] / 2., device)
        })
    }
}

/// Rounds a logical coordinate to whole device pixels, halves toward zero.
///
/// Layout snaps explicit lengths the same way.
pub fn snap_to_device(value: f32, device: f32) -> f32 {
    ((value * device).abs() - 0.5).ceil().copysign(value) / device
}

/// Returns where the overview's top left corner sits in a surface of `size`.
///
/// That is where it was dragged, or the bottom right when it was not, kept inside the surface.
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

/// Returns the overview's scale, in its pixels per layout unit.
pub fn overview_scale(graph: &Graph) -> f32 {
    ((OVERVIEW_SIZE[0] - 16.) / graph.size[0])
        .min((OVERVIEW_SIZE[1] - OVERVIEW_HEADER - 16.) / graph.size[1])
}

/// Returns the camera that fits the whole graph in the surface.
///
/// When the overview is shown with its top left corner at `overview` and would cover the graph, the
/// graph is fitted into the free space above, below, left or right of it, whichever allows the
/// largest zoom.
pub fn fit(graph: &Graph, size: [f32; 2], overview: Option<[f32; 2]>) -> ([f32; 2], f32) {
    let whole = graph.fit(size);
    let Some([x, y]) = overview else {
        return whole;
    };
    let [right, bottom] = [x + OVERVIEW_SIZE[0], y + OVERVIEW_SIZE[1]];
    let covers = |(center, scale): ([f32; 2], f32)| {
        let left = (0. - center[0]) * scale + size[0] / 2.;
        let top = (0. - center[1]) * scale + size[1] / 2.;
        let (width, height) = (graph.size[0] * scale, graph.size[1] * scale);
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
    .map(|area| graph.fit_within(size, area))
    .max_by(|a, b| a.1.total_cmp(&b.1))
    .unwrap_or(whole)
}

/// An area in world pixels, given as `[left, top, right, bottom]`.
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
/// That is `previous` while it still holds `visible` with `keep` of a screen to spare on every
/// side. Otherwise it is `visible` grown by `grow` screens, on whole device pixels. Building ahead
/// lets a pan move what was built instead of building again.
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

    #[test]
    fn snapped_rows_tile_their_block() {
        for device in [1., 1.25, 1.5, 2.] {
            for scale in [0.15, 0.37, 0.8, 1., 1.33, 2.71, 3.] {
                let top = snap_to_device(103.37, device);
                let mut edge = top;
                for row in 1..=40 {
                    let next = snap_to_device(103.37 + 24. * row as f32 * scale, device);
                    assert!(next >= edge);
                    // Whole device pixels, so layout keeps them as they are.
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
        assert_eq!(fit(&graph, size, None), whole);
        let corner = overview_position(None, size);
        let (center, scale) = fit(&graph, size, Some(corner));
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
