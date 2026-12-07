//! The graph state of a program view, which outlives every mount of the view.
//!
//! It holds the laid-out graph, the camera, requests that wait for a layout, the overview and the
//! text selection.

use std::sync::{Arc, Weak};

use kirin_app::knowledge::Knowledge;
use kirin_app::program_view::graph::Graph;
use kirin_core::program::Program;
use zgui::prelude::*;

use crate::panels::program::graph::camera::{
    Camera, DETAIL_SCALE, LABEL_SCALE, MAX_SCALE, MIN_SCALE,
};
use crate::panels::program::graph::motion::{
    Coast, DURATION, Debounce, Inertia, Tween, keeps_layout,
};
use crate::panels::program::graph::text_selection::{TextSelection, TooLarge};

/// Identifies the function and snapshot a graph was laid out for.
///
/// Weak anchors keep an allocation's address from being reused while a key is held, so two
/// snapshots with the same revision differ.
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

/// A laid-out graph, what it was laid out for, and the snapshot its lines index.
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

/// A camera move asked for before the graph it needs is laid out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CameraAction {
    /// Centre the selected block.
    Center,
    /// Pan as little as reveals the selected instruction.
    Reveal,
    /// Entering Graph fits a function other than the camera's, or centres the selected block.
    ///
    /// The block is centred only when it is out of view.
    Present,
}

/// The overview's place, per view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Overview {
    pub visible: bool,
    /// Where the user dragged the overview. `None` keeps it in the bottom right corner.
    pub position: Option<[f32; 2]>,
}

/// The graph state of a program view.
///
/// Create it with the view's model, and give it to every `GraphView` mounted for that view.
///
/// `GraphView`: crate::panels::program::graph::GraphView
#[derive(Clone, Copy)]
pub struct GraphState {
    /// The camera as shown.
    pub(crate) camera: RwSignal<Camera, LocalStorage>,
    /// The zoom the graph is laid out and painted at, which the camera's zoom scales.
    ///
    /// It holds while a zoom is in progress. Once the zoom settles, it follows the camera when
    /// [`keeps_layout`] says the two are too far apart, or when they show a different level of
    /// detail.
    pub(crate) laid_out_zoom: Memo<f32>,
    /// Controls whether a zoom is in progress.
    zooming: RwSignal<bool, LocalStorage>,
    /// Ends the zoom in progress once zoom input pauses.
    zoom_settle: Debounce,
    pub(crate) laid: RwSignal<Option<Laid>, LocalStorage>,
    /// Controls whether a layout runs on the worker, one at a time.
    pub(crate) busy: RwSignal<bool, LocalStorage>,
    pub(crate) pending: RwSignal<Option<CameraAction>, LocalStorage>,
    pub(crate) fit_pending: RwSignal<bool, LocalStorage>,
    pub(crate) overview: RwSignal<Overview, LocalStorage>,
    /// The surface's size in CSS pixels, once laid out.
    pub(crate) size: RwSignal<[f32; 2], LocalStorage>,
    pub(crate) text: TextSelection,
    /// Wheel steps and zoom keys ease toward their target.
    pub(crate) motion: Tween,
    /// Where the running motion ends.
    pub(crate) target: StoredValue<Option<Camera>, LocalStorage>,
    /// Follows touchpad panning, which coasts on after the fingers lift.
    pub(crate) inertia: Inertia,
    /// The mounted view's frame clock, which motions run on.
    pub(crate) timers: StoredValue<Option<Timers>, LocalStorage>,
    /// The mounted view's surface.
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
            let detail = |zoom: f32| (zoom >= DETAIL_SCALE, zoom >= LABEL_SCALE);
            match laid_out {
                Some(&laid_out)
                    if zooming
                        || (keeps_layout(zoom, laid_out) && detail(zoom) == detail(laid_out)) =>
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

    /// Ends the zoom in progress, so that the graph may be laid out at the camera's zoom.
    ///
    /// This runs when zoom input pauses and when the view goes away.
    pub(crate) fn end_zoom(self) {
        self.zoom_settle.cancel();
        if self.zooming.try_get_untracked() == Some(true) {
            self.zooming.set(false);
        }
    }

    // Holds the layout zoom until zoom input pauses.
    fn zoom_in_progress(self, timers: &Timers) {
        if !self.zooming.get_untracked() {
            self.zooming.set(true);
        }
        self.zoom_settle
            .after_pause(timers, move || self.end_zoom());
    }

    /// Zooms by `factor` at once, keeping the surface point `at` still, for a touchpad's
    /// continuous zoom.
    pub(crate) fn zoom_now(self, factor: f32, at: [f32; 2]) {
        self.settle();
        if let Some(timers) = self.timers.get_value() {
            self.zoom_in_progress(&timers);
        }
        let size = self.size.get_untracked();
        self.camera.update(|c| *c = c.zoomed_at(factor, at, size));
    }

    /// Returns the camera a new step starts from: the running motion's target, or the camera.
    fn base(self) -> Camera {
        self.target
            .get_value()
            .filter(|_| self.motion.running())
            .unwrap_or_else(|| self.camera.get_untracked())
    }

    /// Eases the camera to `target`.
    ///
    /// If `anchor` is a point on the surface, the layout point under it stays still throughout,
    /// which is how zooming around the pointer should feel.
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

    /// Carries the camera on with `coast` after a touchpad gesture lifts.
    ///
    /// Any other motion, or a touchpad gesture or press, stops it.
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

    /// Zooms smoothly by `factor`, keeping the surface point `at` still. Without `at`, the centre
    /// stays still.
    pub(crate) fn zoom_smoothly(self, factor: f32, at: Option<[f32; 2]>) {
        let size = self.size.get_untracked();
        let at = at.unwrap_or([size[0] / 2., size[1] / 2.]);
        let Some(timers) = self.timers.get_value() else {
            self.camera.update(|c| *c = c.zoomed_at(factor, at, size));
            return;
        };
        // More steps on the way go on from where the running motion was going.
        let target_scale = (self.base().zoom() * factor).clamp(MIN_SCALE, MAX_SCALE);
        let from = self.camera.get_untracked();
        let target = from.zoomed_at(target_scale / from.zoom(), at, size);
        // The zoom also ends when a pan replaces this motion before it arrives.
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

    /// Restores a camera (history, session) and drops camera moves still waiting for a layout.
    pub fn set_camera(self, camera: Camera) {
        self.motion.stop();
        self.pending.set(None);
        self.fit_pending.set(false);
        if self.camera.get_untracked() != camera {
            self.camera.set(camera);
        }
    }

    /// Centres the selected block, once its graph is laid out.
    pub fn center(self) {
        self.pending.set(Some(CameraAction::Center));
    }

    /// Pans just far enough to show the selected instruction. Used when the cursor moves in Graph.
    pub fn reveal(self) {
        self.pending.set(Some(CameraAction::Reveal));
    }

    /// Fits the function (Fit function).
    pub fn fit(self) {
        self.fit_pending.set(true);
    }

    /// Presents the graph when the view switches to Graph.
    ///
    /// A function other than the camera's is fitted. Otherwise the selected block is centred, when
    /// it is out of view.
    pub fn present(self) {
        self.pending.set(Some(CameraAction::Present));
    }

    /// Zooms by `factor` around the centre, or back to 100% when `factor` is `None`. The view's
    /// zoom keys call this.
    pub fn zoom(self, factor: Option<f32>) {
        let base = self.base().zoom();
        let factor = factor.unwrap_or(1. / base);
        self.zoom_smoothly(factor, None);
    }

    /// Returns the mounted surface and, while the row holding `cursor` is on it, that row's box.
    ///
    /// The box is given in CSS pixels from the top left corner of the surface, as x, y, width and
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

    /// Returns the graph's text selection, which is cleared when the address selection changes.
    pub fn text_selection(self) -> TextSelection {
        self.text
    }

    /// Returns the selected graph text, with instructions between the ends in address order.
    ///
    /// Returns `Ok(None)` when no text is selected.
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
