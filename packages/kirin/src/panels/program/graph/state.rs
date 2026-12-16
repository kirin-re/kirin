//! Graph state of a program view that outlives each mount.
//!
//! The state consists of the laid-out graph, the camera, camera moves that wait for a layout, the
//! overview, and text selection.

use std::sync::{Arc, Weak};

use kirin_app::knowledge::Knowledge;
use kirin_app::program_view::graph::Graph;
use kirin_core::program::Program;
use zgui::prelude::*;

use crate::panels::program::graph::camera::{
    Camera, DETAIL_SCALE, LABEL_SCALE, MAX_SCALE, MIN_SCALE, TEXT_BAR_SCALE,
};
use crate::panels::program::graph::motion::{
    Coast, DURATION, Debounce, Inertia, Tween, keeps_layout,
};
use crate::panels::program::graph::text_selection::{TextSelection, TooLarge};

/// Key identifying the function and snapshot a graph was laid out for.
///
/// The key contains weak references to the snapshots. Their addresses cannot be reused while the
/// key exists, so two snapshots with the same revision still compare as different.
#[derive(Clone, Debug)]
pub struct GraphKey {
    pub start: u64,
    program: Weak<Program>,
    knowledge: Option<Weak<Knowledge>>,
}

impl GraphKey {
    pub fn new(start: u64, program: &Arc<Program>, knowledge: Option<&Arc<Knowledge>>) -> Self {
        Self {
            start,
            program: Arc::downgrade(program),
            knowledge: knowledge.map(Arc::downgrade),
        }
    }
}

impl PartialEq for GraphKey {
    fn eq(&self, other: &Self) -> bool {
        self.start == other.start
            && self.program.ptr_eq(&other.program)
            && match (&self.knowledge, &other.knowledge) {
                (None, None) => true,
                (Some(a), Some(b)) => a.ptr_eq(b),
                _ => false,
            }
    }
}

/// Graph laid out for `key`. The lines of the graph index into `program`.
#[derive(Clone)]
pub struct Laid {
    pub key: GraphKey,
    pub graph: Arc<Graph>,
    pub program: Arc<Program>,
}

impl PartialEq for Laid {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key && Arc::ptr_eq(&self.graph, &other.graph)
    }
}

/// Camera move requested before the graph that it needs is laid out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CameraAction {
    /// Centers the selected block.
    Center,
    /// Pans as little as needed to show the selected instruction.
    Reveal,
    /// Presents the graph when the view switches to Graph.
    ///
    /// Fits the function if the camera shows another function. Otherwise, centers the selected
    /// block if it is out of view.
    Present,
}

/// Visibility and position of the overview, kept for each program view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Overview {
    pub visible: bool,
    /// Position where the user dragged the overview, or `None` for the bottom-right corner.
    pub position: Option<[f32; 2]>,
}

/// Graph state for a program view.
///
/// Created by the program view model and shared across every `GraphView` mounted for that view.
/// Each mount draws it with [`GraphView`](crate::panels::program::graph::view::GraphView).
#[derive(Clone, Copy)]
pub struct GraphState {
    /// Camera that the view shows. A running motion moves it toward `target`.
    pub(crate) camera: RwSignal<Camera, LocalStorage>,
    /// Layout and paint zoom level, scaled visually by the camera's zoom.
    ///
    /// The value does not change during a zoom. Once the zoom settles, it follows the camera when
    /// [`keeps_layout`] returns `false` for the two, or when they show a different level of detail.
    pub(crate) laid_out_zoom: Memo<f32>,
    /// Controls whether a zoom is in progress.
    zooming: RwSignal<bool, LocalStorage>,
    /// Debounce that calls `end_zoom` once zoom input pauses.
    zoom_settle: Debounce,
    /// Last graph that finished laying out. It may be for another function or snapshot.
    pub(crate) laid: RwSignal<Option<Laid>, LocalStorage>,
    /// Controls whether a layout runs on the worker. Only one runs at a time.
    pub(crate) busy: RwSignal<bool, LocalStorage>,
    /// Camera move that waits for the graph and surface size.
    pub(crate) pending: RwSignal<Option<CameraAction>, LocalStorage>,
    /// Controls whether a fit waits for the graph and surface size.
    pub(crate) fit_pending: RwSignal<bool, LocalStorage>,
    pub(crate) overview: RwSignal<Overview, LocalStorage>,
    /// Size of the surface in CSS pixels once it is laid out.
    pub(crate) size: RwSignal<[f32; 2], LocalStorage>,
    pub(crate) text: TextSelection,
    /// Motion that eases wheel steps and zoom keys toward their target.
    pub(crate) motion: Tween,
    /// End point of the running motion.
    pub(crate) target: StoredValue<Option<Camera>, LocalStorage>,
    /// Tracker of touchpad panning, which coasts on after the fingers lift.
    pub(crate) inertia: Inertia,
    /// Frame clock of the mounted view. Motions run on it.
    pub(crate) timers: StoredValue<Option<Timers>, LocalStorage>,
    /// Surface of the mounted view.
    pub(crate) surface: StoredValue<Option<NodeRef>, LocalStorage>,
}

impl Default for GraphState {
    fn default() -> Self {
        Self::new()
    }
}

impl GraphState {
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
            laid: RwSignal::new_local(None),
            busy: RwSignal::new_local(false),
            pending: RwSignal::new_local(None),
            fit_pending: RwSignal::new_local(false),
            overview: RwSignal::new_local(Overview {
                visible: true,
                position: None,
            }),
            size: RwSignal::new_local([0., 0.]),
            text: TextSelection::new(),
            motion: Tween::new(),
            target: StoredValue::new_local(None),
            inertia: Inertia::new(),
            timers: StoredValue::new_local(None),
            surface: StoredValue::new_local(None),
        }
    }

    /// Stops any motion where it is.
    pub(crate) fn settle(self) {
        self.motion.stop();
    }

    /// Ends the active zoom so that the graph can be laid out at the camera's zoom.
    ///
    /// This runs when zoom input pauses and when the view is removed.
    pub(crate) fn end_zoom(self) {
        self.zoom_settle.cancel();
        if self.zooming.try_get_untracked() == Some(true) {
            self.zooming.set(false);
        }
    }

    // The layout zoom is left alone until zoom input pauses.
    fn zoom_in_progress(self, timers: &Timers) {
        if !self.zooming.get_untracked() {
            self.zooming.set(true);
        }
        self.zoom_settle
            .after_pause(timers, move || self.end_zoom());
    }

    /// Zooms by `factor` at once while anchoring surface point `at`.
    ///
    /// Used for the continuous zoom of a touchpad.
    pub(crate) fn zoom_now(self, factor: f32, at: [f32; 2]) {
        self.settle();
        if let Some(timers) = self.timers.get_value() {
            self.zoom_in_progress(&timers);
        }
        let size = self.size.get_untracked();
        self.camera.update(|c| *c = c.zoomed_at(factor, at, size));
    }

    /// Returns the starting camera for a new step.
    ///
    /// Returns the target of the running motion if one is active, or the current camera otherwise.
    fn base(self) -> Camera {
        self.target
            .get_value()
            .filter(|_| self.motion.running())
            .unwrap_or_else(|| self.camera.get_untracked())
    }

    /// Eases the camera to `target`.
    ///
    /// If `anchor` is a point on the surface, the layout point under it is kept still throughout.
    /// Zooming around the pointer uses this.
    fn ease_to(self, target: Camera, anchor: Option<[f32; 2]>) {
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
    ///
    /// Any other motion, touchpad gesture, or press stops it.
    pub(crate) fn coast(self, coast: Coast) {
        let Some(timers) = self.timers.get_value() else {
            return;
        };
        // A coast has no end point, so a wheel step during it starts from the camera.
        self.target.set_value(None);
        let camera = self.camera;
        coast.run(self.motion, &timers, move |delta| {
            camera.update(|c| *c = c.panned(delta));
        });
    }

    /// Pans smoothly by `delta` surface pixels, as for a wheel step.
    pub(crate) fn pan_smoothly(self, delta: [f32; 2]) {
        let base = self.base();
        self.ease_to(base.panned(delta), None);
    }

    /// Zooms smoothly by `factor` while anchoring surface point `at`.
    ///
    /// Anchors the surface center when `at` is `None`.
    pub(crate) fn zoom_smoothly(self, factor: f32, at: Option<[f32; 2]>) {
        let size = self.size.get_untracked();
        let at = at.unwrap_or([size[0] / 2., size[1] / 2.]);
        let Some(timers) = self.timers.get_value() else {
            self.camera.update(|c| *c = c.zoomed_at(factor, at, size));
            return;
        };
        // A step that arrives during a motion builds on the target of the motion.
        let target_scale = (self.base().zoom() * factor).clamp(MIN_SCALE, MAX_SCALE);
        let from = self.camera.get_untracked();
        let target = from.zoomed_at(target_scale / from.zoom(), at, size);
        // If a pan replaces this motion before it arrives, the zoom ends when input pauses.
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

    /// Restores a camera from navigation history or the session and drops pending camera moves.
    pub fn set_camera(self, camera: Camera) {
        self.motion.stop();
        self.pending.set(None);
        self.fit_pending.set(false);
        if self.camera.get_untracked() != camera {
            self.camera.set(camera);
        }
    }

    /// Centers the selected block once its graph is laid out.
    pub fn center(self) {
        self.pending.set(Some(CameraAction::Center));
    }

    /// Pans only as far as needed to show the selected instruction.
    ///
    /// The program view calls this when the cursor moves in Graph.
    pub fn reveal(self) {
        self.pending.set(Some(CameraAction::Reveal));
    }

    /// Fits the whole function on the surface once its graph is laid out.
    pub fn fit(self) {
        self.fit_pending.set(true);
    }

    /// Presents the graph when the view switches to Graph.
    ///
    /// Fits the function if it differs from the camera's current function; otherwise centers the
    /// selected block if it is out of view.
    pub fn present(self) {
        self.pending.set(Some(CameraAction::Present));
    }

    /// Zooms by `factor` around the center, or back to 100% if `factor` is `None`.
    ///
    /// Invoked by the program view's zoom commands.
    pub fn zoom(self, factor: Option<f32>) {
        let base = self.base().zoom();
        let factor = factor.unwrap_or(1. / base);
        self.zoom_smoothly(factor, None);
    }

    /// Returns the mounted surface and the bounding box of the row at `cursor`, if visible.
    ///
    /// The box is given in CSS pixels from the top left corner of the surface as x, y, width, and
    /// height.
    pub fn cursor_row(self, cursor: u64) -> (Option<NodeRef>, Option<[f32; 4]>) {
        let surface = self.surface.try_get_value().flatten();
        let row = self.laid.with_untracked(|laid| {
            let laid = laid.as_ref()?;
            let node = laid.graph.node_at(cursor)?;
            let line = node.lines.iter().find(|line| {
                let instruction = &laid.program.instructions[line.index];
                instruction.address <= cursor
                    && cursor - instruction.address < instruction.bytes.len() as u64
            })?;
            let camera = self.camera.get_untracked();
            let (scale, size) = (camera.zoom(), self.size.get_untracked());
            let x = (node.origin[0] - camera.center[0]) * scale + size[0] / 2.;
            let y = (node.origin[1] + line.offset - camera.center[1]) * scale + size[1] / 2.;
            let (width, height) = (
                node.size[0] * scale,
                kirin_app::program_view::graph::INSTRUCTION_HEIGHT * scale,
            );
            let shown = x + width > 0. && x < size[0] && y >= 0. && y + height <= size[1];
            shown.then_some([x, y, width, height])
        });
        (surface, row)
    }

    /// Returns the graph's text selection.
    ///
    /// The program view clears it when the address selection changes.
    pub fn text_selection(self) -> TextSelection {
        self.text
    }

    /// Returns the selected graph text.
    ///
    /// Instructions between the two ends are joined in program order.
    ///
    /// Returns `Ok(None)` if no text is selected.
    ///
    /// # Errors
    ///
    /// Returns `TooLarge` if the selection is too large to copy.
    pub fn copy_text(self) -> Result<Option<String>, TooLarge> {
        let laid = self.laid.get_untracked();
        let lines: std::collections::HashMap<u64, &str> = laid
            .iter()
            .flat_map(|laid| laid.graph.nodes.iter().flat_map(|node| &node.lines))
            .map(|line| (line.index as u64, line.assembly.text.as_str()))
            .collect();
        self.text
            .copy_text(|order| lines.get(&order).map(|text| (*text).to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_keys_distinguish_snapshots_with_the_same_revision() {
        let first = Arc::new(kirin_core::program::sample());
        let second = Arc::new(first.as_ref().clone());
        assert_eq!(first.revision, second.revision);
        let key = GraphKey::new(0x1000, &first, None);
        assert!(key == GraphKey::new(0x1000, &first.clone(), None));
        assert!(key != GraphKey::new(0x1000, &second, None));
        assert!(key != GraphKey::new(0x1040, &first, None));
        let anchor = key.program.clone();
        drop(first);
        assert!(anchor.upgrade().is_none());
        assert!(anchor.ptr_eq(&key.program));
    }
}
