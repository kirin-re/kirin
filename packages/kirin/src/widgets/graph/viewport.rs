//! Shared reactive camera, zoom, pan, and overview state for graph panels.

use zgui::geom::CssPx;
use zgui::prelude::*;

use super::camera::{Camera, DETAIL_SCALE, LABEL_SCALE, MAX_SCALE, MIN_SCALE, TEXT_BAR_SCALE, fit};
use super::motion::{Coast, DURATION, Debounce, Inertia, Tween, keeps_layout, stepped};

/// Formats `value` as CSS pixels when finite.
pub fn px(value: f32) -> Option<String> {
    value.is_finite().then(|| format!("{value}px"))
}

/// Visibility and position of a graph overview minimap.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OverviewState {
    pub visible: bool,
    /// Position where the user dragged the overview, or `None` for the bottom-right corner.
    pub position: Option<[f32; 2]>,
}

/// Camera, zoom, pan, and overview state shared by graph surfaces.
#[derive(Clone, Copy)]
pub struct GraphViewport {
    /// Camera that the view shows.
    pub camera: RwSignal<Camera, LocalStorage>,
    /// Layout and paint zoom level, scaled visually by the camera's zoom.
    pub laid_out_zoom: Memo<f32>,
    /// Controls whether a zoom is in progress.
    zooming: RwSignal<bool, LocalStorage>,
    /// Debounce that calls `end_zoom` once zoom input pauses.
    zoom_settle: Debounce,
    /// Visibility and dragged position of the overview.
    pub overview: RwSignal<OverviewState, LocalStorage>,
    /// Size of the surface in CSS pixels once laid out.
    pub size: RwSignal<[f32; 2], LocalStorage>,
    /// Motion that eases wheel steps and zoom keys toward their target.
    pub motion: Tween,
    /// End point of the running motion.
    pub target: StoredValue<Option<Camera>, LocalStorage>,
    /// Tracker of touchpad panning, which coasts after the fingers lift.
    pub inertia: Inertia,
    /// Frame clock of the mounted view. Motions run on it.
    pub timers: StoredValue<Option<Timers>, LocalStorage>,
}

impl Default for GraphViewport {
    fn default() -> Self {
        Self::new()
    }
}

impl GraphViewport {
    pub fn new() -> Self {
        let camera = RwSignal::new_local(Camera::default());
        let zooming = RwSignal::new_local(false);
        let laid_out_zoom = Memo::new(move |laid_out: Option<&f32>| {
            let zoom = camera.with(Camera::zoom);
            let zooming = zooming.get();
            let detail = |zoom: f32| {
                (
                    zoom >= TEXT_BAR_SCALE,
                    zoom >= DETAIL_SCALE,
                    zoom >= LABEL_SCALE,
                )
            };
            match laid_out {
                Some(&laid_out)
                    if detail(zoom) == detail(laid_out)
                        && ((zooming && zoom >= laid_out) || keeps_layout(zoom, laid_out)) =>
                {
                    laid_out
                }
                _ => zoom,
            }
        });
        Self {
            camera,
            laid_out_zoom,
            zooming,
            zoom_settle: Debounce::new(),
            overview: RwSignal::new_local(OverviewState {
                visible: true,
                position: None,
            }),
            size: RwSignal::new_local([0., 0.]),
            motion: Tween::new(),
            target: StoredValue::new_local(None),
            inertia: Inertia::new(),
            timers: StoredValue::new_local(None),
        }
    }

    /// Stops any motion where it is.
    pub fn settle(self) {
        self.motion.stop();
    }

    /// Ends the active zoom so that the graph can be laid out at the camera's zoom.
    pub fn end_zoom(self) {
        self.zoom_settle.cancel();
        if self.zooming.try_get_untracked() == Some(true) {
            self.zooming.set(false);
        }
    }

    fn zoom_in_progress(self, timers: &Timers) {
        if !self.zooming.get_untracked() {
            self.zooming.set(true);
        }
        self.zoom_settle
            .after_pause(timers, move || self.end_zoom());
    }

    /// Zooms by `factor` at once while anchoring surface point `at`.
    pub fn zoom_now(self, factor: f32, at: [f32; 2]) {
        self.settle();
        if let Some(timers) = self.timers.get_value() {
            self.zoom_in_progress(&timers);
        }
        let size = self.size.get_untracked();
        self.camera.update(|c| *c = c.zoomed_at(factor, at, size));
    }

    /// Returns the starting camera for a new step.
    pub fn base(self) -> Camera {
        self.target
            .get_value()
            .filter(|_| self.motion.running())
            .unwrap_or_else(|| self.camera.get_untracked())
    }

    /// Eases the camera to `target`.
    pub fn ease_to(self, target: Camera, anchor: Option<[f32; 2]>) {
        self.settle();
        let from = self.camera.get_untracked();
        let Some(timers) = self.timers.get_value() else {
            self.camera.set(target);
            return;
        };
        self.target.set_value(Some(target));
        let camera = self.camera;
        let size = self.size.get_untracked();
        self.motion.run(&timers, DURATION, move |p| {
            let p = p as f32;
            let next = if p >= 1.0 {
                target
            } else if let Some(at) = anchor {
                let ratio = target.zoom() / from.zoom();
                from.zoomed_at(ratio.powf(p), at, size)
            } else {
                Camera {
                    center: std::array::from_fn(|axis| {
                        from.center[axis] + (target.center[axis] - from.center[axis]) * p
                    }),
                    scale: from.zoom() + (target.zoom() - from.zoom()) * p,
                    ..target
                }
            };
            camera.set(next);
        });
    }

    /// Continues moving the camera with `coast` after a touchpad gesture lifts.
    pub fn coast(self, coast: Coast) {
        let Some(timers) = self.timers.get_value() else {
            return;
        };
        self.target.set_value(None);
        let camera = self.camera;
        coast.run(self.motion, &timers, move |delta| {
            camera.update(|c| *c = c.panned(delta));
        });
    }

    /// Pans smoothly by `delta` surface pixels.
    pub fn pan_smoothly(self, delta: [f32; 2]) {
        let base = self.base();
        self.ease_to(base.panned(delta), None);
    }

    /// Zooms smoothly by `factor` while anchoring surface point `at` (or center when `None`).
    pub fn zoom_smoothly(self, factor: f32, at: Option<[f32; 2]>) {
        let size = self.size.get_untracked();
        let at = at.unwrap_or([size[0] / 2., size[1] / 2.]);
        let Some(timers) = self.timers.get_value() else {
            self.camera.update(|c| *c = c.zoomed_at(factor, at, size));
            return;
        };
        let target_scale = (self.base().zoom() * factor).clamp(MIN_SCALE, MAX_SCALE);
        let from = self.camera.get_untracked();
        let target = from.zoomed_at(target_scale / from.zoom(), at, size);
        self.zoom_in_progress(&timers);
        self.target.set_value(Some(target));
        let camera = self.camera;
        self.motion.run(&timers.clone(), DURATION, move |p| {
            if p >= 1.0 {
                camera.set(target);
                self.zoom_in_progress(&timers);
            } else {
                let ratio = target.zoom() / from.zoom();
                camera.set(from.zoomed_at(ratio.powf(p as f32), at, size));
            }
        });
    }

    /// Zooms by `factor` around the center, or back to 100% if `factor` is `None`.
    pub fn zoom(self, factor: Option<f32>) {
        let base = self.base().zoom();
        let factor = factor.unwrap_or(1. / base);
        self.zoom_smoothly(factor, None);
    }

    /// Handles a wheel event for zooming (with primary modifier) and panning.
    pub fn wheel(self, ev: &mut EventCx<'_, events::Wheel>, local: [f32; 2]) {
        let delta = ev.delta.to_pixels(CssPx(24.));
        let (dx, dy) = (delta.width.0, delta.height.0);
        let stepped = stepped(&ev.delta, (**ev).phase);
        if ev.modifiers.held().primary() {
            let factor = crate::widgets::wheel::zoom(&ev.delta);
            if stepped {
                self.zoom_smoothly(factor, Some(local));
            } else {
                self.zoom_now(factor, local);
            }
        } else if stepped {
            self.pan_smoothly([dx, dy]);
        } else {
            self.settle();
            self.camera.update(|c| *c = c.panned([dx, dy]));
            if let Some(coast) = self.inertia.follow((**ev).phase, [dx, dy], ev.timestamp) {
                self.coast(coast);
            }
        }
        ev.prevent_default();
        ev.stop_propagation();
    }

    /// Zooms the viewport around `local` in response to a touchpad pinch gesture.
    pub fn pinch(self, ev: &mut EventCx<'_, events::Pinch>, local: [f32; 2]) {
        if (**ev).phase == zgui::vocab::PinchPhase::Moved && ev.delta != 0.0 {
            let factor = (1.0 + ev.delta).clamp(0.1, 10.0) as f32;
            self.zoom_now(factor, local);
        }
        ev.prevent_default();
        ev.stop_propagation();
    }

    /// Returns the currently visible area in layout coordinates as `[x, y, width, height]`.
    pub fn visible_rect(self) -> [f32; 4] {
        let (camera, size) = (self.camera.get(), self.size.get());
        let scale = camera.zoom();
        let (width, height) = (size[0] / scale, size[1] / scale);
        [
            camera.center[0] - width / 2.,
            camera.center[1] - height / 2.,
            width,
            height,
        ]
    }

    /// Fits `graph_size` into the current surface size, avoiding the overview when visible.
    pub fn fit_now(self, graph_size: [f32; 2], function: Option<u64>) {
        let size = self.size.get_untracked();
        if size[0] <= 0. || size[1] <= 0. {
            return;
        }
        let overview = self.overview.get_untracked();
        let avoid = overview
            .visible
            .then(|| super::camera::overview_position(overview.position, size));
        let (center, scale) = fit(graph_size, size, avoid);
        self.settle();
        self.camera.set(Camera {
            center,
            scale,
            function,
        });
    }
}
