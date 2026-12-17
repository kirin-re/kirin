//! Graph state of a program view that outlives each mount.
//!
//! The state consists of the laid-out graph, the shared [`GraphViewport`], pending camera moves,
//! and text selection.

use std::sync::{Arc, Weak};

use kirin_app::knowledge::Knowledge;
use kirin_app::pcode::Pcode;
use kirin_app::program_view::graph::Graph;
use kirin_core::program::Program;
use zgui::prelude::*;

use crate::panels::program::graph::text_selection::{TextSelection, TooLarge};
use crate::widgets::graph::{Camera, GraphViewport};

/// Key identifying the function and snapshot a graph was laid out for.
///
/// The key contains weak references to the snapshots. Their addresses cannot be reused while the
/// key exists, so two snapshots with the same revision still compare as different.
#[derive(Clone, Debug)]
pub struct GraphKey {
    pub start: u64,
    program: Weak<Program>,
    knowledge: Option<Weak<Knowledge>>,
    pcode: Option<Weak<Pcode>>,
}

impl GraphKey {
    pub fn new(
        start: u64,
        program: &Arc<Program>,
        knowledge: Option<&Arc<Knowledge>>,
        pcode: Option<&Arc<Pcode>>,
    ) -> Self {
        Self {
            start,
            program: Arc::downgrade(program),
            knowledge: knowledge.map(Arc::downgrade),
            pcode: pcode.map(Arc::downgrade),
        }
    }
}

impl PartialEq for GraphKey {
    fn eq(&self, other: &Self) -> bool {
        fn opt_eq<T>(a: &Option<Weak<T>>, b: &Option<Weak<T>>) -> bool {
            match (a, b) {
                (None, None) => true,
                (Some(a), Some(b)) => a.ptr_eq(b),
                _ => false,
            }
        }
        self.start == other.start
            && self.program.ptr_eq(&other.program)
            && opt_eq(&self.knowledge, &other.knowledge)
            && opt_eq(&self.pcode, &other.pcode)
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

/// Graph state for a program view.
///
/// Created by the program view model and shared across every `GraphView` mounted for that view.
/// Each mount draws it with [`GraphView`](crate::panels::program::graph::view::GraphView).
#[derive(Clone, Copy)]
pub struct GraphState {
    pub(crate) viewport: GraphViewport,
    /// Last graph that finished laying out. It may be for another function or snapshot.
    pub(crate) laid: RwSignal<Option<Laid>, LocalStorage>,
    /// Controls whether a layout runs on the worker. Only one runs at a time.
    pub(crate) busy: RwSignal<bool, LocalStorage>,
    /// Camera move that waits for the graph and surface size.
    pub(crate) pending: RwSignal<Option<CameraAction>, LocalStorage>,
    /// Controls whether a fit waits for the graph and surface size.
    pub(crate) fit_pending: RwSignal<bool, LocalStorage>,
    pub(crate) text: TextSelection,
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
        Self {
            viewport: GraphViewport::new(),
            laid: RwSignal::new_local(None),
            busy: RwSignal::new_local(false),
            pending: RwSignal::new_local(None),
            fit_pending: RwSignal::new_local(false),
            text: TextSelection::new(),
            surface: StoredValue::new_local(None),
        }
    }

    /// Restores a camera from navigation history or the session and drops pending camera moves.
    pub fn set_camera(self, camera: Camera) {
        self.viewport.motion.stop();
        self.pending.set(None);
        self.fit_pending.set(false);
        if self.viewport.camera.get_untracked() != camera {
            self.viewport.camera.set(camera);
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
        self.viewport.zoom(factor);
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
            let camera = self.viewport.camera.get_untracked();
            let (scale, size) = (camera.zoom(), self.viewport.size.get_untracked());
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
        let key = GraphKey::new(0x1000, &first, None, None);
        assert!(key == GraphKey::new(0x1000, &first.clone(), None, None));
        assert!(key != GraphKey::new(0x1000, &second, None, None));
        assert!(key != GraphKey::new(0x1040, &first, None, None));
        let pcode = Arc::new(Pcode::default());
        assert!(key != GraphKey::new(0x1000, &first, None, Some(&pcode)));
        let anchor = key.program.clone();
        drop(first);
        assert!(anchor.upgrade().is_none());
        assert!(anchor.ptr_eq(&key.program));
    }
}
