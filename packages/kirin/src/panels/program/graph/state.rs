//! The graph state of a program view, which outlives every mount of the view.
//!
//! It holds the laid-out graph, the camera, requests that wait for a layout, the overview and the
//! text selection.

use std::sync::{Arc, Weak};

use kirin_app::knowledge::Knowledge;
use kirin_app::program_view::graph::Graph;
use kirin_core::program::Program;
use zgui::prelude::*;

use crate::panels::program::graph::camera::{Camera, MAX_SCALE, MIN_SCALE};
use crate::panels::program::graph::motion::{DURATION, Tween};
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
    pub(crate) camera: RwSignal<Camera, LocalStorage>,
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
    /// The mounted view's frame clock, which motions run on.
    pub(crate) timers: StoredValue<Option<Timers>, LocalStorage>,
    /// The zoom shown while a zoom eases: the scale over the camera's, about a surface point.
    ///
    /// Frames scale what is laid out, and the camera takes the new zoom once, at the end.
    pub(crate) preview: RwSignal<Option<(f32, [f32; 2])>, LocalStorage>,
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
        Self {
            camera: RwSignal::new_local(Camera::default()),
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
            timers: StoredValue::new_local(None),
            preview: RwSignal::new_local(None),
            surface: StoredValue::new_local(None),
        }
    }

    /// Stops any motion, giving the camera a zoom that was only shown scaled.
    pub(crate) fn settle(self) {
        self.motion.stop();
        if let Some(Some((ratio, at))) = self.preview.try_get_untracked() {
            self.preview.set(None);
            let size = self.size.get_untracked();
            self.camera.update(|c| *c = c.zoomed_at(ratio, at, size));
        }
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

    /// Pans smoothly by `delta` surface pixels, as for a wheel step.
    pub(crate) fn pan_smoothly(self, delta: [f32; 2]) {
        let base = self.base();
        self.ease_to(base.panned(delta), None);
    }

    /// Zooms smoothly by `factor`, keeping the surface point `at` still. Without `at`, the centre
    /// stays still.
    pub(crate) fn zoom_smoothly(self, factor: f32, at: Option<[f32; 2]>) {
        let size = self.size.get_untracked();
        let Some(timers) = self.timers.get_value() else {
            let at = at.unwrap_or([size[0] / 2., size[1] / 2.]);
            self.camera.update(|c| *c = c.zoomed_at(factor, at, size));
            return;
        };
        let committed = self.camera.get_untracked();
        // A zoom on its way keeps its anchor; more steps go on from where it was going.
        let (shown, at) = match self.preview.get_untracked() {
            Some((ratio, anchor)) => (committed.zoom() * ratio, anchor),
            None => {
                if self.motion.running() {
                    self.settle();
                }
                (
                    self.camera.get_untracked().zoom(),
                    at.unwrap_or([size[0] / 2., size[1] / 2.]),
                )
            }
        };
        let committed = self.camera.get_untracked();
        let base = self
            .target
            .get_value()
            .filter(|_| self.motion.running() && self.preview.get_untracked().is_some())
            .map_or(shown, |t| t.zoom());
        let target_scale = (base * factor).clamp(MIN_SCALE, MAX_SCALE);
        let target = committed.zoomed_at(target_scale / committed.zoom(), at, size);
        self.target.set_value(Some(target));
        let preview = self.preview;
        let camera = self.camera;
        self.motion.run(&timers, DURATION, move |p| {
            if p >= 1.0 {
                preview.set(None);
                camera.set(target);
            } else {
                let scale = shown + (target.zoom() - shown) * p as f32;
                preview.set(Some((scale / committed.zoom(), at)));
            }
        });
    }

    /// Restores a camera (history, session) and drops camera moves still waiting for a layout.
    pub fn set_camera(self, camera: Camera) {
        self.motion.stop();
        self.preview.set(None);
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
