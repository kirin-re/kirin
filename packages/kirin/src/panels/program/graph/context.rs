//! Graph host requests and context.
//!
//! The graph sends requests to its host, and its blocks and rows read a reactive context while a
//! `GraphView` is mounted.

use std::ops::Range;
use std::rc::Rc;

use kirin_core::Selection;
use zgui::geom::{Css, CssPx, Rect};
use zgui::prelude::*;

use crate::panels::program::graph::camera::{Area, snap_to_device};
use crate::panels::program::graph::text_selection::TextSelection;

/// Request that the graph sends to the program view that hosts it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Request {
    /// Request to select the instruction at this address. It is sent when its row is pressed.
    Select(u64),
    /// Request to extend the selection to this address. It is sent on Shift+press, or when the
    /// pointer drags over the rows of a block.
    Extend(u64),
    /// Request to select the whole block that starts at this address. It is sent when its heading
    /// is pressed.
    SelectBlock(u64),
    /// Request to go to this address and record it in the history. Links and edge labels send it.
    Navigate(u64),
    /// Request to follow the reference of the instruction at this address. It is sent when its
    /// address is double-clicked.
    Follow(u64),
    /// Notice that the pointer is over a link to `target`. The host should show a preview of the
    /// target.
    ///
    /// The bounds of the text of the link are in CSS pixels from the corner of the window.
    Hover {
        target: u64,
        bounds: Rect<CssPx, Css>,
    },
    /// Request to take focus. It is sent when the surface is pressed or the toolbar is clicked.
    Focus,
}

/// Handler that the host provides for [`Request`]s.
pub type Requests = Rc<dyn Fn(Request)>;

/// Reactive values that blocks and rows read while the graph is shown.
#[derive(Clone, Copy)]
pub(crate) struct Ctx {
    pub scale: Memo<f32>,
    pub device: Signal<f32, LocalStorage>,
    /// Area in world pixels for which blocks and rows are mounted.
    pub area: Memo<(f32, Area)>,
    pub selection: Signal<Selection, LocalStorage>,
    pub cursor: Memo<u64>,
    pub selected_block: Memo<Option<u64>>,
    pub text: TextSelection,
}

/// Returns the top and height of a block row that spans the layout range `y0` to `y1`.
///
/// `top` is the layout top of the block. The returned top is relative to the snapped top of the
/// block. The height is in world pixels.
pub(crate) fn slot(top: f32, y0: f32, y1: f32, scale: f32, device: f32) -> (f32, f32) {
    let edge = snap_to_device(top * scale, device);
    let (a, b) = (
        snap_to_device((top + y0) * scale, device),
        snap_to_device((top + y1) * scale, device),
    );
    (a - edge, b - a)
}

/// Returns the range of lines in `node` that intersect `area` as indices into `node.lines`.
pub(crate) fn rows_in(
    node: &kirin_app::program_view::graph::Node,
    area: Area,
    scale: f32,
) -> Range<usize> {
    let top = node.origin[1] * scale;
    let lines = node.visible_lines((area[1] - top - 2.) / scale, (area[3] - top + 2.) / scale);
    if lines.is_empty() {
        return 0..0;
    }
    let stride = std::mem::size_of::<kirin_app::program_view::graph::InstructionLine>();
    let first = (lines.as_ptr() as usize - node.lines.as_ptr() as usize) / stride;
    first..first + lines.len()
}

/// Formats `value` as a CSS length in pixels for a style property.
pub(crate) fn px(value: f32) -> Option<String> {
    Some(format!("{value}px"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kirin_app::program_view::graph::Graph;

    #[test]
    fn rows_in_an_area_are_the_visible_lines() {
        let program = kirin_core::program::sample();
        let graph = Graph::layout(&program, &program.functions[0]);
        let node = graph.nodes.iter().max_by_key(|n| n.lines.len()).unwrap();
        let everything = rows_in(node, [-1e6, -1e6, 1e6, 1e6], 1.);
        assert_eq!(everything, 0..node.lines.len());
        assert_eq!(rows_in(node, [0., -1e6, 10., -1e5], 1.), 0..0);
    }

    #[test]
    fn slots_tile_from_the_block_top() {
        let (top, height) = slot(103.37, 36., 60., 0.37, 1.5);
        let (next, _) = slot(103.37, 60., 84., 0.37, 1.5);
        assert!((top + height - next).abs() < 1e-4);
    }
}
