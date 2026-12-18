//! Control-flow graph layout and geometry queries for a function.
//!
//! `Graph::layout` makes a `Node` for each block, including its instruction rows. It then places
//! the nodes and routes the edges with triskel. The `overview` submodule scales the drawing for the
//! fixed-size overview, and `spatial` contains the rectangle indexes for the viewport and hit-test
//! queries.

pub mod overview;

mod addresses;
mod spatial;

use kirin_core::program::{Function, Program};
use std::collections::BTreeMap;

//
// MARK: Graph model
//
/// Height of a block's heading in layout coordinates.
pub const BLOCK_HEADER_HEIGHT: f32 = 36.;

/// Height of one instruction row in layout coordinates.
pub const INSTRUCTION_HEIGHT: f32 = 24.;

/// Space around the drawing.
const MARGIN: f32 = 24.;

/// Space between blocks side by side. It leaves room for edges and labels.
const NODE_GAP: f64 = 48.;

/// Space between rows of blocks. It leaves room for edges and labels.
const LAYER_GAP: f64 = 64.;

/// Basic block of a laid-out graph, drawn as a box with its instruction rows.
#[derive(Clone, Debug)]
pub struct Node {
    /// Start address of the block.
    pub start: u64,

    /// Exclusive end address of the block.
    pub end: u64,

    /// Top-left corner in layout coordinates.
    pub origin: [f32; 2],

    /// Width and height in layout coordinates.
    pub size: [f32; 2],

    /// Heading above the block.
    ///
    /// Shows the name and start address, or `Block` with the address when the block has no name.
    pub title: String,

    /// Instruction rows in address order.
    pub lines: Vec<InstructionLine>,

    /// Comment shown below the entry block's heading.
    pub function_comment: Option<String>,
}

/// Instruction row of a block. It is drawn below its label row if it has one.
#[derive(Clone, Debug)]
pub struct InstructionLine {
    /// Index of the instruction in `program.instructions`.
    pub index: usize,

    /// Vertical offset of the instruction row from the top of the block, below any label row.
    pub offset: f32,

    /// Label shown above the instruction.
    pub label: Option<String>,

    /// Text of the instruction with the kind of each token span.
    pub assembly: crate::assembly::Line,

    /// Byte ranges of `assembly.text` that contain an address, each with its address.
    pub links: Vec<(std::ops::Range<usize>, u64)>,

    /// If true, the address column is shown on this row. Continuation P-code lines hide it.
    pub show_address: bool,
}

/// Part of a block under a point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    /// Heading of the block.
    Header,

    /// Function comment below the entry block's heading.
    Comment,

    /// Instruction row or the label above it, as an index into `Node::lines`.
    Line(usize),
}

impl Node {
    /// Returns the rows that intersect a vertical viewport in block-local layout coordinates.
    ///
    /// A label belongs to the instruction that follows it. The label must remain visible even when
    /// that instruction is just below the viewport.
    pub fn visible_lines(&self, top: f32, bottom: f32) -> &[InstructionLine] {
        if top >= bottom {
            return &[];
        }
        let first = self
            .lines
            .partition_point(|line| line.offset + INSTRUCTION_HEIGHT <= top);
        let end = self.lines.partition_point(|line| {
            line.offset
                - if line.label.is_some() {
                    INSTRUCTION_HEIGHT
                } else {
                    0.
                }
                < bottom
        });
        &self.lines[first..end.max(first)]
    }

    /// Returns the part of the block that is `y` below its top edge.
    ///
    /// Returns `None` when `y` is outside the block.
    pub fn hit(&self, y: f32) -> Option<Hit> {
        if !(0. ..self.size[1]).contains(&y) {
            return None;
        }
        if y < BLOCK_HEADER_HEIGHT {
            return Some(Hit::Header);
        }
        if self.function_comment.is_some() && y < BLOCK_HEADER_HEIGHT + INSTRUCTION_HEIGHT {
            return Some(Hit::Comment);
        }
        let index = self
            .lines
            .partition_point(|line| line.offset + INSTRUCTION_HEIGHT <= y);
        (index < self.lines.len()).then_some(Hit::Line(index))
    }

    /// Returns the centre of the block in layout coordinates.
    pub fn center(&self) -> [f32; 2] {
        [
            self.origin[0] + self.size[0] / 2.,
            self.origin[1] + self.size[1] / 2.,
        ]
    }
}

/// Routed edge between two blocks.
#[derive(Clone, Debug)]
pub struct Edge {
    /// Start address of the source block.
    pub source: u64,

    /// Start address of the destination block.
    pub destination: u64,

    /// Text shown beside the edge.
    pub label: String,

    /// Points of the routed line in layout coordinates.
    pub points: Vec<[f32; 2]>,
}

/// Laid-out control-flow graph of one function.
#[derive(Clone, Debug)]
pub struct Graph {
    /// Blocks in `Function::blocks` order.
    pub nodes: Vec<Node>,

    /// Routed edges grouped by source block in block order.
    pub edges: Vec<Edge>,

    /// Width and height of the whole drawing.
    pub size: [f32; 2],

    /// Block rectangles scaled for the fixed-size overview.
    pub overview: Vec<overview::Rect>,

    /// Number of hexadecimal digits used for addresses.
    pub address_digits: usize,
    addresses: addresses::Addresses,
    node_index: spatial::Index,
    edge_index: spatial::Index,
}

//
// MARK: Layout
//
impl Graph {
    /// Lays out the graph of `function` in `program` without user knowledge.
    pub fn layout(program: &Program, function: &Function) -> Self {
        Self::layout_with_knowledge(program, function, None)
    }

    /// Lays out `function`'s graph in `program`, applying `knowledge` if provided.
    pub fn layout_with_knowledge(
        program: &Program,
        function: &Function,
        knowledge: Option<&crate::knowledge::Knowledge>,
    ) -> Self {
        Self::layout_with_pcode(program, function, knowledge, None)
    }

    /// Lays out `function`'s graph in `program`, rendering lifted instructions as P-code when
    /// `pcode` is provided.
    pub fn layout_with_pcode(
        program: &Program,
        function: &Function,
        knowledge: Option<&crate::knowledge::Knowledge>,
        pcode: Option<&crate::pcode::Pcode>,
    ) -> Self {
        let address_digits = if program
            .regions
            .iter()
            .any(|r| r.end().unwrap_or(r.start) > u32::MAX as u64)
        {
            16
        } else {
            8
        };

        let indices: BTreeMap<_, _> = function
            .blocks
            .iter()
            .enumerate()
            .map(|(i, b)| (b.start, i))
            .collect();

        let mut nodes: Vec<_> = function
            .blocks
            .iter()
            .map(|block| {
                let begin = program
                    .instructions
                    .partition_point(|i| i.address < block.start);
                let end = program
                    .instructions
                    .partition_point(|i| i.address < block.end);

                let function_comment = (block.start == function.start)
                    .then(|| {
                        knowledge
                            .and_then(|knowledge| {
                                knowledge.value(
                                    &program.location(function.start),
                                    crate::knowledge::Property::FunctionComment,
                                )
                            })
                            .map(|text| format!("; {}", crate::knowledge::annotation_preview(text)))
                    })
                    .flatten();

                let mut height = BLOCK_HEADER_HEIGHT
                    + if function_comment.is_some() {
                        INSTRUCTION_HEIGHT
                    } else {
                        0.
                    };

                let mut lines = Vec::with_capacity(end.saturating_sub(begin));
                for index in begin..end {
                    let instruction = &program.instructions[index];
                    let label = (instruction.address != block.start)
                        .then(|| crate::symbols::name(program, knowledge, instruction.address))
                        .flatten()
                        .map(str::to_owned);
                    if label.is_some() {
                        height += INSTRUCTION_HEIGHT;
                    }
                    if let Some(pcode_lines) = pcode.and_then(|map| {
                        map.format_instruction(program, knowledge, instruction.address)
                    }) {
                        let comment = knowledge.and_then(|k| {
                            k.value(
                                &program.location(instruction.address),
                                crate::knowledge::Property::Comment,
                            )
                        });
                        for (op_index, pcode_line) in pcode_lines.iter().enumerate() {
                            let offset = height;
                            height += INSTRUCTION_HEIGHT;
                            let mut line = pcode_line.line.clone();
                            if op_index == 0
                                && let Some(comment) = comment
                            {
                                let start = line.text.len();
                                line.text.push_str(&format!(
                                    "  ; {}",
                                    crate::knowledge::annotation_preview(comment)
                                ));
                                line.tokens
                                    .push((start..line.text.len(), crate::assembly::Kind::Comment));
                            }
                            lines.push(InstructionLine {
                                index,
                                offset,
                                label: if op_index == 0 { label.clone() } else { None },
                                assembly: line,
                                links: pcode_line.links.clone(),
                                show_address: op_index == 0,
                            });
                        }
                        continue;
                    }
                    let offset = height;
                    height += INSTRUCTION_HEIGHT;
                    let mut assembly = crate::assembly::instruction(
                        &program.architecture,
                        &instruction.mnemonic,
                        &crate::symbols::operands(
                            program,
                            knowledge,
                            instruction.address,
                            &instruction.operands,
                            instruction.target,
                        ),
                        false,
                    );
                    if let Some(comment) = knowledge.and_then(|k| {
                        k.value(
                            &program.location(instruction.address),
                            crate::knowledge::Property::Comment,
                        )
                    }) {
                        let start = assembly.text.len();
                        assembly.text.push_str(&format!(
                            "  ; {}",
                            crate::knowledge::annotation_preview(comment)
                        ));
                        assembly
                            .tokens
                            .push((start..assembly.text.len(), crate::assembly::Kind::Comment));
                    }
                    let links = crate::symbols::reference_ranges(
                        program,
                        knowledge,
                        instruction,
                        &assembly,
                    );
                    lines.push(InstructionLine {
                        index,
                        offset,
                        label,
                        assembly,
                        links,
                        show_address: true,
                    });
                }

                let name = crate::symbols::name(program, knowledge, block.start);
                let width = lines
                    .iter()
                    .map(|line| {
                        (address_digits + 4 + line.assembly.text.chars().count()).max(
                            line.label
                                .as_ref()
                                .map_or(0, |label| label.chars().count() + 1),
                        )
                    })
                    .chain(name.map(|name| name.chars().count() + address_digits + 6))
                    .chain(
                        function_comment
                            .as_ref()
                            .map(|text| crate::program_view::linear::text::columns(text)),
                    )
                    .max()
                    .unwrap_or(30) as f32
                    * 8.5
                    + 24.;

                let title = name.map_or_else(
                    || tr!("graph-block", address = format!("0x{:x}", block.start)),
                    |name| format!("{name} · 0x{:x}", block.start),
                );
                Node {
                    start: block.start,
                    end: block.end,
                    origin: [0.; 2],
                    size: [width.max(280.), height],
                    title,
                    lines,
                    function_comment,
                }
            })
            .collect();

        let (edges, size) = place(function, &indices, &mut nodes);
        let node_index = spatial::Index::new(
            nodes
                .iter()
                .enumerate()
                .map(|(id, node)| {
                    (
                        id,
                        spatial::Rect(
                            node.origin,
                            [node.origin[0] + node.size[0], node.origin[1] + node.size[1]],
                        ),
                    )
                })
                .collect(),
        );

        let edge_index = spatial::Index::new(
            edges
                .iter()
                .enumerate()
                .filter_map(|(id, edge)| {
                    let first = *edge.points.first()?;
                    let mut low = first;
                    let mut high = first;

                    for point in &edge.points {
                        for axis in 0..2 {
                            low[axis] = low[axis].min(point[axis]);
                            high[axis] = high[axis].max(point[axis]);
                        }
                    }
                    Some((id, spatial::Rect(low, high)))
                })
                .collect(),
        );

        let overview = overview::build(&nodes, size);
        let addresses = addresses::Addresses::new(nodes.iter().map(|node| (node.start, node.end)));

        Self {
            nodes,
            edges,
            size,
            overview,
            address_digits,
            addresses,
            node_index,
            edge_index,
        }
    }

    //
    // MARK: Geometry queries
    //
    /// Returns the indices of the nodes that intersect the rectangle from `low` to `high`.
    pub fn visible_nodes(&self, low: [f32; 2], high: [f32; 2]) -> Vec<usize> {
        self.node_index.intersecting(spatial::Rect(low, high))
    }

    /// Returns the indices of the edges that intersect the rectangle from `low` to `high`.
    pub fn visible_edges(&self, low: [f32; 2], high: [f32; 2]) -> Vec<usize> {
        self.edge_index.intersecting(spatial::Rect(low, high))
    }

    /// Returns the index of the block under `point` and which part of that block is there.
    ///
    /// `point` is in layout coordinates.
    pub fn hit(&self, point: [f32; 2]) -> Option<(usize, Hit)> {
        self.node_index
            .intersecting(spatial::Rect(point, point))
            .into_iter()
            .rev()
            .find_map(|index| {
                let node = &self.nodes[index];
                (node.origin[0] <= point[0] && point[0] < node.origin[0] + node.size[0])
                    .then(|| node.hit(point[1] - node.origin[1]))
                    .flatten()
                    .map(|hit| (index, hit))
            })
    }

    /// Returns the block that contains `address`.
    pub fn node_at(&self, address: u64) -> Option<&Node> {
        self.addresses.at(address).map(|index| &self.nodes[index])
    }

    /// Returns the centre and scale that fit the whole graph in `viewport`.
    pub fn fit(&self, viewport: [f32; 2]) -> ([f32; 2], f32) {
        self.fit_within(viewport, [0., 0., viewport[0], viewport[1]])
    }

    /// Returns the centre and scale that fit the whole graph in `area`.
    ///
    /// `area` is `[x, y, width, height]` in viewport pixels. The returned centre is the layout
    /// point to draw at the middle of the viewport, which puts the middle of the graph at the
    /// middle of `area`.
    ///
    /// The scale is between 0.15 and 1. A small graph is not enlarged, and a large one can extend
    /// past `area`.
    pub fn fit_within(&self, viewport: [f32; 2], area: [f32; 4]) -> ([f32; 2], f32) {
        fit_size(self.size, viewport, area)
    }

    /// Returns the centre that shows the instruction at `address` with the least panning.
    ///
    /// The scale does not change. If the row is already in view with a 16-pixel margin, `center` is
    /// returned. If the row is taller than the viewport, its start is kept in view.
    ///
    /// `center` is also returned unchanged when `scale` or a side of `viewport` is not a positive,
    /// finite number, or when no block or row contains `address`.
    pub fn reveal_instruction(
        &self,
        program: &Program,
        address: u64,
        mut center: [f32; 2],
        scale: f32,
        viewport: [f32; 2],
    ) -> [f32; 2] {
        if !scale.is_finite() || scale <= 0. || viewport.iter().any(|v| !v.is_finite() || *v <= 0.)
        {
            return center;
        }
        let Some(node) = self.node_at(address) else {
            return center;
        };
        let Some(line) = node.lines.iter().find(|line| {
            let instruction = &program.instructions[line.index];
            instruction.address <= address
                && address - instruction.address < instruction.bytes.len() as u64
        }) else {
            return center;
        };
        let origin = [node.origin[0], node.origin[1] + line.offset];
        let size = [node.size[0], INSTRUCTION_HEIGHT];

        for axis in 0..2 {
            let half = (viewport[axis] / 2. - 16.).max(1.) / scale;

            // For a row taller than the viewport, only one centre is valid. That centre keeps the
            // start of the row visible.
            let end = origin[axis] + size[axis].min(half * 2.);
            center[axis] = center[axis].clamp(end - half, origin[axis] + half);
        }
        center
    }
}

/// Returns the centre and scale that fit a graph of `graph_size` into `area` within `viewport`.
pub fn fit_size(graph_size: [f32; 2], viewport: [f32; 2], area: [f32; 4]) -> ([f32; 2], f32) {
    let scale = (area[2] / graph_size[0])
        .min(area[3] / graph_size[1])
        .clamp(0.15, 1.);
    (
        [
            graph_size[0] / 2. - (area[0] + area[2] / 2. - viewport[0] / 2.) / scale,
            graph_size[1] / 2. - (area[1] + area[3] / 2. - viewport[1] / 2.) / scale,
        ],
        scale,
    )
}

//
// MARK: Placement
//
// Places the sized `nodes` and routes the edges of the function with triskel.
//
// triskel lays out each single-entry, single-exit region (e.g. an `if` or a loop body) as a
// unit, so nesting in the code shows as nesting in the graph. Its edges are orthogonal. Returns the
// edges and the drawing size.
fn place(
    function: &Function,
    indices: &BTreeMap<u64, usize>,
    nodes: &mut [Node],
) -> (Vec<Edge>, [f32; 2]) {
    let mut graph = triskel::Graph::with_capacity(nodes.len(), nodes.len() * 2);

    for node in nodes.iter() {
        graph.add_node(f64::from(node.size[0]), f64::from(node.size[1]));
    }

    // Edges keyed by triskel's identity in insertion order.
    let mut routed = Vec::new();

    for (index, block) in function.blocks.iter().enumerate() {
        for edge in &block.edges {
            if let Some(&target) = indices.get(&edge.destination)
                && let Ok(id) = graph.add_edge(triskel::NodeId(index), triskel::NodeId(target))
            {
                routed.push((id, block.start, edge));
            }
        }
    }
    let options = triskel::Options {
        entry: indices
            .get(&function.start)
            .map(|&index| triskel::NodeId(index)),
        node_spacing: NODE_GAP,
        layer_spacing: LAYER_GAP,
        margin: f64::from(MARGIN),
        ..Default::default()
    };
    let layout = match std::panic::catch_unwind(|| triskel::layout(&graph, &options)) {
        Ok(Ok(layout)) => layout,
        Ok(Err(error)) => {
            log::warn!(target: "kirin::graph", "Graph layout failed at 0x{:x} ({error}); blocks are stacked", function.start);
            return stacked(function, indices, nodes);
        }
        Err(_) => {
            log::warn!(target: "kirin::graph", "Graph layout panicked at 0x{:x}; blocks are stacked", function.start);
            return stacked(function, indices, nodes);
        }
    };

    for (node, placed) in nodes.iter_mut().zip(&layout.nodes) {
        node.origin = [placed.origin.x as f32, placed.origin.y as f32];
    }
    let edges = routed
        .into_iter()
        .filter_map(|(id, source, edge)| {
            Some(Edge {
                source,
                destination: edge.destination,
                label: edge.label.clone(),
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

// Stacks the blocks in one column in `function.blocks` order and joins each edge with a
// straight line from the source's bottom to the target's top.
//
// This layout is the fallback when triskel fails.
fn stacked(
    function: &Function,
    indices: &BTreeMap<u64, usize>,
    nodes: &mut [Node],
) -> (Vec<Edge>, [f32; 2]) {
    let mut y = MARGIN;
    let mut width = 0f32;

    for node in nodes.iter_mut() {
        node.origin = [MARGIN, y];
        y += node.size[1] + LAYER_GAP as f32;
        width = width.max(node.size[0]);
    }
    let mut edges = Vec::new();

    for (index, block) in function.blocks.iter().enumerate() {
        for edge in &block.edges {
            let Some(&target) = indices.get(&edge.destination) else {
                continue;
            };
            let (a, b) = (&nodes[index], &nodes[target]);
            edges.push(Edge {
                source: block.start,
                destination: edge.destination,
                label: edge.label.clone(),
                points: vec![
                    [a.center()[0], a.origin[1] + a.size[1]],
                    [b.center()[0], b.origin[1]],
                ],
            });
        }
    }
    (edges, [width + 2. * MARGIN, y])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn viewport_rows_keep_partial_instructions_and_labels() {
        let mut node = Node {
            start: 0,
            end: 3,
            origin: [0.; 2],
            size: [300., 156.],
            title: String::new(),
            lines: [36., 84., 108.]
                .into_iter()
                .enumerate()
                .map(|(index, offset)| InstructionLine {
                    index,
                    offset,
                    label: (index == 1).then(|| "label".into()),
                    assembly: crate::assembly::Line {
                        text: String::new(),
                        tokens: vec![],
                    },
                    links: vec![],
                    show_address: true,
                })
                .collect(),
            function_comment: None,
        };
        let indices = |top, bottom| {
            node.visible_lines(top, bottom)
                .iter()
                .map(|l| l.index)
                .collect::<Vec<_>>()
        };
        assert_eq!(indices(59., 61.), [0, 1]);
        assert_eq!(indices(60., 84.), [1]);
        assert_eq!(indices(107., 109.), [1, 2]);
        assert!(indices(-100., 36.).is_empty());
        assert!(indices(132., 200.).is_empty());
        assert!(indices(100., 100.).is_empty());

        // The label row above line 1 belongs to line 1.
        let hits = [-1., 0., 35., 36., 60., 83., 84., 131., 140., 156.].map(|y| node.hit(y));
        assert_eq!(
            hits,
            [
                None,
                Some(Hit::Header),
                Some(Hit::Header),
                Some(Hit::Line(0)),
                Some(Hit::Line(1)),
                Some(Hit::Line(1)),
                Some(Hit::Line(1)),
                Some(Hit::Line(2)),
                None,
                None,
            ]
        );

        node.function_comment = Some("; note".into());
        assert_eq!(node.hit(40.), Some(Hit::Comment));
        node.lines.clear();
        assert!(node.visible_lines(0., 100.).is_empty());
        assert_eq!(node.hit(100.), None);
    }

    #[test]
    fn hits_find_the_block_and_row_under_a_point() {
        let program = kirin_core::program::sample();
        let graph = Graph::layout(&program, &program.functions[0]);

        for (index, node) in graph.nodes.iter().enumerate() {
            let x = node.origin[0] + 1.;
            assert_eq!(
                graph.hit([x, node.origin[1] + 1.]),
                Some((index, Hit::Header))
            );
            let line = &node.lines[0];
            assert_eq!(
                graph.hit([x, node.origin[1] + line.offset + 1.]),
                Some((index, Hit::Line(0)))
            );
            assert_eq!(graph.hit([node.origin[0] - 1., node.origin[1] + 1.]), None);
        }
        assert_eq!(graph.hit([-10., -10.]), None);
    }

    #[test]
    fn very_large_block_materializes_only_viewport_rows() {
        let node = Node {
            start: 0,
            end: 100_000,
            origin: [0.; 2],
            size: [300., 2_400_036.],
            title: String::new(),
            lines: (0..100_000)
                .map(|index| InstructionLine {
                    index,
                    offset: BLOCK_HEADER_HEIGHT + index as f32 * INSTRUCTION_HEIGHT,
                    label: None,
                    assembly: crate::assembly::Line {
                        text: String::new(),
                        tokens: vec![],
                    },
                    links: vec![],
                    show_address: true,
                })
                .collect(),
            function_comment: None,
        };

        for index in [0, 50_000, 99_900] {
            let top = node.lines[index].offset;
            let rows = node.visible_lines(top, top + 600.);
            assert_eq!(rows.len(), 25);
            assert_eq!(rows[0].index, index);
        }
    }

    #[test]
    fn fit_within_centres_the_graph_in_the_area() {
        let program = kirin_core::program::sample();
        let graph = Graph::layout(&program, program.functions.iter().next().unwrap());
        let viewport = [800., 600.];
        let area = [0., 0., 600., 400.];
        let (center, scale) = graph.fit_within(viewport, area);
        let project = |p: [f32; 2]| {
            [
                (p[0] - center[0]) * scale + viewport[0] / 2.,
                (p[1] - center[1]) * scale + viewport[1] / 2.,
            ]
        };
        let [left, top] = project([0., 0.]);
        let [right, bottom] = project(graph.size);

        assert!(left >= -0.01 && top >= -0.01 && right <= 600.01 && bottom <= 400.01);
        assert!(((left + right) / 2. - 300.).abs() < 0.01);
        assert!(((top + bottom) / 2. - 200.).abs() < 0.01);
        assert_eq!(
            graph.fit(viewport),
            graph.fit_within(viewport, [0., 0., 800., 600.])
        );
    }

    #[test]
    fn annotations_expand_geometry_and_reveal_interior_instruction_bytes() {
        use crate::knowledge::{Knowledge, Property};
        let program = kirin_core::program::sample();
        let path = std::env::temp_dir().join(format!("kirin-graph-{}.kirin", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let knowledge = Knowledge::load_at(&program, None, path.clone())
            .unwrap()
            .edit(
                0,
                &program,
                program.location(0x1001),
                Property::Name,
                "prepare_frame".into(),
            )
            .unwrap()
            .edit(
                1,
                &program,
                program.location(0x1001),
                Property::Comment,
                "Preserve caller frame\nDetails stay in Context".into(),
            )
            .unwrap();
        let plain = Graph::layout(&program, &program.functions[0]);
        let graph = Graph::layout_with_knowledge(&program, &program.functions[0], Some(&knowledge));
        let node = graph.node_at(0x1001).unwrap();
        let original = plain.node_at(0x1001).unwrap();
        assert_eq!(node.size[1], original.size[1] + INSTRUCTION_HEIGHT);
        assert!(node.size[0] > original.size[0]);
        let line = node
            .lines
            .iter()
            .find(|line| program.instructions[line.index].address == 0x1001)
            .unwrap();
        assert_eq!(line.label.as_deref(), Some("prepare_frame"));
        assert!(line.assembly.text.contains("; Preserve caller frame"));
        assert!(!line.assembly.text.contains('\n'));
        assert!(
            line.assembly
                .tokens
                .iter()
                .any(|(_, kind)| *kind == crate::assembly::Kind::Comment)
        );

        let center = graph.reveal_instruction(&program, 0x1002, [2000., 2000.], 1., [200., 100.]);
        let y = node.origin[1] + line.offset;
        assert!(y - center[1] + 50. >= 16.);
        assert!(y + INSTRUCTION_HEIGHT - center[1] + 50. <= 84.);
        assert_eq!(
            center,
            graph.reveal_instruction(&program, 0x1001, [2000., 2000.], 1., [200., 100.])
        );

        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn keyboard_reveal_keeps_visible_rows_still_and_reveals_offscreen_rows() {
        let program = kirin_core::program::sample();
        let graph = Graph::layout(&program, &program.functions[0]);
        let (center, scale) = graph.fit([1000., 800.]);

        assert_eq!(
            graph.reveal_instruction(&program, 0x1001, center, scale, [1000., 800.]),
            center
        );

        let viewport = [200., 100.];
        let moved = graph.reveal_instruction(&program, 0x1001, [2000., 2000.], 2., viewport);
        let node = graph.node_at(0x1001).unwrap();
        let y = node.origin[1] + BLOCK_HEADER_HEIGHT + INSTRUCTION_HEIGHT;
        assert!((y - moved[1]) * 2. + viewport[1] / 2. >= 16.);
        assert!((y + INSTRUCTION_HEIGHT - moved[1]) * 2. + viewport[1] / 2. <= viewport[1] - 16.);
        assert_eq!(
            graph.reveal_instruction(&program, 0x1001, moved, 2., viewport),
            moved
        );
        assert_eq!(
            graph.reveal_instruction(&program, 0x2000, center, scale, viewport),
            center
        );
        assert_eq!(
            graph.reveal_instruction(&program, 0x1001, center, scale, [0., 0.]),
            center
        );
    }

    #[test]
    fn layout_preserves_every_block_and_routes_cycles_without_overlap() {
        let mut program = kirin_core::program::sample();
        let function = &mut program.functions[0];
        let start = function.blocks[0].start;

        function
            .blocks
            .last_mut()
            .unwrap()
            .edges
            .push(kirin_core::program::Edge {
                destination: start,
                label: "loop".into(),
            });

        let graph = Graph::layout(&program, &program.functions[0]);
        assert_eq!(graph.nodes.len(), program.functions[0].blocks.len());
        assert!(
            graph
                .edges
                .iter()
                .any(|e| e.label == "loop" && e.points.len() == 6)
        );

        for (i, a) in graph.nodes.iter().enumerate() {
            assert!(graph.node_at(a.start).is_some());

            for b in graph.nodes.iter().skip(i + 1) {
                assert!(
                    a.origin[0] + a.size[0] <= b.origin[0]
                        || b.origin[0] + b.size[0] <= a.origin[0]
                        || a.origin[1] + a.size[1] <= b.origin[1]
                        || b.origin[1] + b.size[1] <= a.origin[1]
                );
            }
        }

        let (center, scale) = graph.fit([800., 600.]);
        assert!(center.iter().all(|v| v.is_finite()) && scale.is_finite());
    }
}
