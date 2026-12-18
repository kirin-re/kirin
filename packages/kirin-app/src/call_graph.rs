//! Call graph layout for a function's callers and callees.
//!
//! Collects direct callers and callees of the focused function from the reference index, then
//! places nodes and routes orthogonal edges with triskel.

use std::collections::{BTreeMap, BTreeSet};

use kirin_core::program::{Function, Program, ReferenceKind};

use crate::program_view::graph::{fit_size, overview};
use crate::references;

/// Height of one function card in layout coordinates.
pub const NODE_HEIGHT: f32 = 46.;

const MIN_NODE_WIDTH: f32 = 148.;
const MAX_NODE_WIDTH: f32 = 280.;
const CHARACTER_WIDTH: f32 = 8.5;
const MARGIN: f32 = 24.;
const NODE_GAP: f64 = 48.;
const LAYER_GAP: f64 = 64.;

/// Role of a function node relative to the centered function.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeRole {
    /// Focused function at the center of the call graph.
    Root,
    /// Direct caller of the focused function.
    Caller,
    /// Direct callee of the focused function.
    Callee,
    /// Function that both calls and is called by the focused function.
    Both,
}

/// Function node in a laid-out call graph.
#[derive(Clone, Debug)]
pub struct CallNode {
    /// Start address of the function.
    pub start: u64,
    /// Display name of the function.
    pub name: String,
    /// Formatted hexadecimal start address.
    pub address: String,
    /// Role relative to the focused function.
    pub role: NodeRole,
    /// Top-left corner in layout coordinates.
    pub origin: [f32; 2],
    /// Width and height in layout coordinates.
    pub size: [f32; 2],
}

/// Directed call edge between two nodes in a [`CallGraph`].
#[derive(Clone, Debug)]
pub struct CallEdge {
    /// Index of the caller node in [`CallGraph::nodes`].
    pub source: usize,
    /// Index of the callee node in [`CallGraph::nodes`].
    pub target: usize,
    /// Routed polyline points in layout coordinates.
    pub points: Vec<[f32; 2]>,
}

/// Laid-out local call graph centered on a function.
#[derive(Clone, Debug)]
pub struct CallGraph {
    /// Start address of the centered function.
    pub root: u64,
    /// Index of the centered function in [`Self::nodes`].
    pub root_index: usize,
    /// Nodes in deterministic address order.
    pub nodes: Vec<CallNode>,
    /// Directed call edges between nodes in [`Self::nodes`].
    pub edges: Vec<CallEdge>,
    /// Total drawing size in layout coordinates.
    pub size: [f32; 2],
    /// Overview rectangles scaled for the minimap.
    pub overview: Vec<overview::Rect>,
}

impl CallGraph {
    /// Builds and lays out the local call graph for `function_start`.
    ///
    /// Includes the centered function, its direct callers, its direct callees, and any call edges
    /// between those functions. Returns `None` when `program` has no function starting at
    /// `function_start`.
    pub fn layout(
        program: &Program,
        references: &references::Index,
        function_start: u64,
    ) -> Option<Self> {
        let root_fn = program
            .function_at(function_start)
            .filter(|f| f.start == function_start)?;

        let mut callers = BTreeSet::new();
        for reference in references.incoming(root_fn.start) {
            if reference.kind != ReferenceKind::Call {
                continue;
            }
            if let Some(caller) = program.function_at(reference.source)
                && caller.start != root_fn.start
            {
                callers.insert(caller.start);
            }
        }

        let mut callees = BTreeSet::new();
        for block in &root_fn.blocks {
            for reference in references.outgoing_in(block.start..block.end) {
                if reference.kind != ReferenceKind::Call {
                    continue;
                }
                if let Some(callee) = program
                    .function_at(reference.target)
                    .filter(|f| f.start == reference.target)
                    && callee.start != root_fn.start
                {
                    callees.insert(callee.start);
                }
            }
        }

        let mut included = BTreeSet::new();
        included.insert(root_fn.start);
        included.extend(callers.iter().copied());
        included.extend(callees.iter().copied());

        let mut indices = BTreeMap::new();
        let mut nodes = Vec::with_capacity(included.len());
        let mut root_index = 0;

        for start in included {
            let Some(function) = program.function_at(start).filter(|f| f.start == start) else {
                continue;
            };
            let index = nodes.len();
            if start == root_fn.start {
                root_index = index;
            }
            indices.insert(start, index);
            let role = if start == root_fn.start {
                NodeRole::Root
            } else {
                match (callers.contains(&start), callees.contains(&start)) {
                    (true, true) => NodeRole::Both,
                    (true, false) => NodeRole::Caller,
                    (false, true) => NodeRole::Callee,
                    (false, false) => unreachable!(),
                }
            };
            nodes.push(build_node(function, role));
        }

        let mut raw_edges = BTreeSet::new();
        for (source_index, node) in nodes.iter().enumerate() {
            let Some(function) = program
                .function_at(node.start)
                .filter(|f| f.start == node.start)
            else {
                continue;
            };
            for block in &function.blocks {
                for reference in references.outgoing_in(block.start..block.end) {
                    if reference.kind != ReferenceKind::Call {
                        continue;
                    }
                    if let Some(&target_index) = indices.get(&reference.target) {
                        raw_edges.insert((source_index, target_index));
                    }
                }
            }
        }

        let (edges, size) = place(root_index, &raw_edges, &mut nodes);
        let overview =
            overview::build_rects(nodes.iter().map(|node| (node.origin, node.size)), size);

        Some(Self {
            root: root_fn.start,
            root_index,
            nodes,
            edges,
            size,
            overview,
        })
    }

    /// Returns the index and node for the function containing `address`.
    pub fn node_at(&self, address: u64) -> Option<(usize, &CallNode)> {
        self.nodes
            .binary_search_by_key(&address, |node| node.start)
            .ok()
            .map(|index| (index, &self.nodes[index]))
    }

    /// Returns the center of `nodes[index]` in layout coordinates.
    pub fn center_of(&self, index: usize) -> [f32; 2] {
        let node = &self.nodes[index];
        [
            node.origin[0] + node.size[0] / 2.,
            node.origin[1] + node.size[1] / 2.,
        ]
    }

    /// Returns the center and scale that fit the whole graph in `viewport`.
    pub fn fit(&self, viewport: [f32; 2]) -> ([f32; 2], f32) {
        fit_size(self.size, viewport, [0., 0., viewport[0], viewport[1]])
    }

    /// Returns indices of nodes whose boxes intersect `[low, high]` in layout coordinates.
    pub fn visible_nodes(&self, low: [f32; 2], high: [f32; 2]) -> Vec<usize> {
        self.nodes
            .iter()
            .enumerate()
            .filter(|(_, node)| {
                node.origin[0] + node.size[0] >= low[0]
                    && node.origin[0] <= high[0]
                    && node.origin[1] + node.size[1] >= low[1]
                    && node.origin[1] <= high[1]
            })
            .map(|(index, _)| index)
            .collect()
    }

    /// Returns indices of edges whose polyline bounds intersect `[low, high]` in layout coordinates.
    pub fn visible_edges(&self, low: [f32; 2], high: [f32; 2]) -> Vec<usize> {
        self.edges
            .iter()
            .enumerate()
            .filter(|(_, edge)| {
                let Some((min_x, max_x, min_y, max_y)) = edge_bounds(&edge.points) else {
                    return false;
                };
                max_x >= low[0] && min_x <= high[0] && max_y >= low[1] && min_y <= high[1]
            })
            .map(|(index, _)| index)
            .collect()
    }
}

fn edge_bounds(points: &[[f32; 2]]) -> Option<(f32, f32, f32, f32)> {
    let first = *points.first()?;
    let (mut min_x, mut max_x) = (first[0], first[0]);
    let (mut min_y, mut max_y) = (first[1], first[1]);
    for &[x, y] in &points[1..] {
        min_x = min_x.min(x);
        max_x = max_x.max(x);
        min_y = min_y.min(y);
        max_y = max_y.max(y);
    }
    Some((min_x, max_x, min_y, max_y))
}

fn build_node(function: &Function, role: NodeRole) -> CallNode {
    let address = format!("{:#x}", function.start);
    let chars = function.name.chars().count().max(address.chars().count());
    let width = (chars as f32 * CHARACTER_WIDTH + 24.).clamp(MIN_NODE_WIDTH, MAX_NODE_WIDTH);
    CallNode {
        start: function.start,
        name: function.name.clone(),
        address,
        role,
        origin: [0., 0.],
        size: [width, NODE_HEIGHT],
    }
}

fn place(
    root_index: usize,
    raw_edges: &BTreeSet<(usize, usize)>,
    nodes: &mut [CallNode],
) -> (Vec<CallEdge>, [f32; 2]) {
    let mut graph = triskel::Graph::with_capacity(nodes.len(), raw_edges.len());
    for node in nodes.iter() {
        graph.add_node(f64::from(node.size[0]), f64::from(node.size[1]));
    }
    let mut routed = Vec::with_capacity(raw_edges.len());
    for &(source, target) in raw_edges {
        if let Ok(id) = graph.add_edge(triskel::NodeId(source), triskel::NodeId(target)) {
            routed.push((id, source, target));
        }
    }
    let options = triskel::Options {
        entry: Some(triskel::NodeId(root_index)),
        node_spacing: NODE_GAP,
        layer_spacing: LAYER_GAP,
        margin: f64::from(MARGIN),
        ..Default::default()
    };
    let layout = match std::panic::catch_unwind(|| triskel::layout(&graph, &options)) {
        Ok(Ok(layout)) => layout,
        Ok(Err(error)) => {
            log::warn!(target: "kirin::call_graph", "Call graph layout failed ({error}); nodes are stacked");
            return stacked(raw_edges, nodes);
        }
        Err(_) => {
            log::warn!(target: "kirin::call_graph", "Call graph layout panicked; nodes are stacked");
            return stacked(raw_edges, nodes);
        }
    };

    for (node, placed) in nodes.iter_mut().zip(&layout.nodes) {
        node.origin = [placed.origin.x as f32, placed.origin.y as f32];
    }
    let edges = routed
        .into_iter()
        .filter_map(|(id, source, target)| {
            Some(CallEdge {
                source,
                target,
                points: layout
                    .edge_points(id)?
                    .iter()
                    .map(|p| [p.x as f32, p.y as f32])
                    .collect(),
            })
        })
        .collect();
    (edges, [layout.size.width as f32, layout.size.height as f32])
}

fn stacked(
    raw_edges: &BTreeSet<(usize, usize)>,
    nodes: &mut [CallNode],
) -> (Vec<CallEdge>, [f32; 2]) {
    let mut y = MARGIN;
    let mut width = 0f32;
    for node in nodes.iter_mut() {
        node.origin = [MARGIN, y];
        y += node.size[1] + LAYER_GAP as f32;
        width = width.max(node.size[0]);
    }
    let edges = raw_edges
        .iter()
        .map(|&(source, target)| {
            let src = &nodes[source];
            let dst = &nodes[target];
            CallEdge {
                source,
                target,
                points: vec![
                    [
                        src.origin[0] + src.size[0] / 2.,
                        src.origin[1] + src.size[1],
                    ],
                    [dst.origin[0] + dst.size[0] / 2., dst.origin[1]],
                ],
            }
        })
        .collect();
    (edges, [width + MARGIN * 2., y + MARGIN])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_program_lays_out_call_graph_for_every_function() {
        let program = kirin_core::program::sample();
        let references = references::Index::new(&program);
        for function in &program.functions {
            let graph = CallGraph::layout(&program, &references, function.start)
                .expect("function should produce a call graph");
            assert_eq!(graph.root, function.start);
            assert_eq!(graph.nodes[graph.root_index].role, NodeRole::Root);
            assert!(graph.size[0] > 0. && graph.size[1] > 0.);
            assert!(!graph.overview.is_empty());
        }
    }
}
