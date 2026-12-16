//! Marks that the graph paints instead of laying out.
//!
//! Edges are painted at every zoom. Below
//! [`DETAIL_SCALE`](crate::panels::program::graph::camera::DETAIL_SCALE), whole blocks are painted
//! too, with their text drawn as bars.
//!
//! Each mark belongs to a [`Layer`] according to its color. A custom element paints in its CSS
//! `color`. Each color is a theme token, so each layer needs an element of its own. Coordinates are
//! whole device pixels measured from the corner of the built area.

use std::ops::Range;

use kirin_app::assembly::{Kind, Line};
use kirin_app::program_view::graph::{BLOCK_HEADER_HEIGHT, Graph, INSTRUCTION_HEIGHT};
use kirin_core::Selection;
use kirin_core::program::Program;
use zgui::elements::kurbo::{BezPath, Point, Vec2};

use crate::panels::program::graph::assembly_style::KINDS;
use crate::panels::program::graph::camera::{Area, CHARACTER_WIDTH, TEXT_BAR_SCALE};

/// Color of marks. The variants are in paint order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    Edge,
    EdgeTrue,
    EdgeFalse,
    EdgeActive,
    EdgeTrueActive,
    EdgeFalseActive,
    Block,
    Header,
    Title,
    Comment,
    Label,
    Selection,
    Address,
    AddressSelected,
    Text,
    /// Words that start in a token of kind `KINDS[n]`.
    Kind(usize),
    Rule,
    Border,
    BorderSelected,
}

/// Number of layers painted before the token kind layers.
const BEFORE: usize = 15;
/// Number of layers, including one for each token kind.
pub const LAYERS: usize = BEFORE + KINDS.len() + 3;

impl Layer {
    pub fn index(self) -> usize {
        match self {
            Self::Edge => 0,
            Self::EdgeTrue => 1,
            Self::EdgeFalse => 2,
            Self::EdgeActive => 3,
            Self::EdgeTrueActive => 4,
            Self::EdgeFalseActive => 5,
            Self::Block => 6,
            Self::Header => 7,
            Self::Title => 8,
            Self::Comment => 9,
            Self::Label => 10,
            Self::Selection => 11,
            Self::Address => 12,
            Self::AddressSelected => 13,
            Self::Text => 14,
            Self::Kind(kind) => BEFORE + kind,
            Self::Rule => BEFORE + KINDS.len(),
            Self::Border => BEFORE + KINDS.len() + 1,
            Self::BorderSelected => BEFORE + KINDS.len() + 2,
        }
    }

    /// Returns the class that gives the layer its color (`graph.css`).
    pub fn class(index: usize) -> &'static str {
        const NAMES: [&str; LAYERS] = [
            "edge",
            "edge-true",
            "edge-false",
            "edge-active",
            "edge-true-active",
            "edge-false-active",
            "block",
            "header",
            "title",
            "comment",
            "label",
            "selection",
            "address",
            "address-selected",
            "text",
            "mnemonic",
            "register",
            "number",
            "string",
            "symbol",
            "punctuation",
            "keyword",
            "kind-comment",
            "kind-address",
            "type",
            "index",
            "guide",
            "rule",
            "border",
            "border-selected",
        ];
        NAMES[index]
    }

    /// Returns the layer of an edge with `label`.
    ///
    /// An edge is active when it touches the selected block.
    fn edge(label: &str, active: bool) -> Self {
        match (label, active) {
            ("true", false) => Self::EdgeTrue,
            ("false", false) => Self::EdgeFalse,
            (_, false) => Self::Edge,
            ("true", true) => Self::EdgeTrueActive,
            ("false", true) => Self::EdgeFalseActive,
            (_, true) => Self::EdgeActive,
        }
    }
}

/// Rectangle given as `[x, y, width, height]`.
pub type Box4 = [f32; 4];

/// Marks of one layer.
#[derive(Default)]
pub struct Marks {
    /// Filled rectangles and their corner radius.
    pub fills: Vec<(Box4, f32)>,
    /// Outlined rectangles, each with its corner radius and line width.
    pub outlines: Vec<(Box4, f32, f32)>,
    /// Filled shapes that are not rectangles (e.g. arrowheads and slanted segments).
    pub path: BezPath,
}

/// Marks painted for one camera, with one [`Marks`] for each layer.
pub struct Scene {
    pub layers: Vec<Marks>,
}

impl Default for Scene {
    fn default() -> Self {
        Self {
            layers: (0..LAYERS).map(|_| Marks::default()).collect(),
        }
    }
}

impl Scene {
    fn fill(&mut self, layer: Layer, rect: Box4, radius: f32) {
        self.layers[layer.index()].fills.push((rect, radius));
    }
}

/// Inputs used to build a scene.
pub struct Input<'a> {
    pub graph: &'a Graph,
    pub program: &'a Program,
    pub selection: &'a Selection,
    /// Address of the cursor. The instruction that covers this address is drawn as selected.
    pub cursor: u64,
    /// Zoom in world pixels per layout unit.
    pub scale: f32,
    /// Device pixels per CSS pixel.
    pub device: f32,
    /// Area in world pixels to build. Its top-left corner is the scene's coordinate origin.
    pub area: Area,
    /// If true, blocks are left to the element tree, and only edges are painted.
    pub detailed: bool,
}

/// Returns `true` if the instruction at `address`, which is `len` bytes long, is selected.
pub fn selected(selection: &Selection, cursor: u64, address: u64, len: usize) -> bool {
    selection.contains(address) || cursor.checked_sub(address).is_some_and(|o| o < len as u64)
}

/// Builds the marks inside `input.area`.
///
/// Adds the edges first, and then the blocks unless `input.detailed` is set.
pub fn build(input: &Input) -> Scene {
    let mut scene = Scene::default();
    let Input {
        graph,
        scale,
        device,
        area,
        ..
    } = *input;
    // Converts world pixels to device pixels, measured from the corner of the area and rounded to
    // whole pixels.
    let x = |v: f32| ((v - area[0]) * device).round();
    let y = |v: f32| ((v - area[1]) * device).round();
    let low = [area[0] / scale, area[1] / scale];
    let high = [area[2] / scale, area[3] / scale];
    let selected_block = graph.node_at(input.cursor).map(|node| node.start);
    let arrow = (5. * scale).clamp(1.5, 5.) * device;
    for index in graph.visible_edges(low, high) {
        let edge = &graph.edges[index];
        let active =
            selected_block == Some(edge.source) || selected_block == Some(edge.destination);
        let width = if active { 2. } else { 1. } * device;
        let points: Vec<[f32; 2]> = edge
            .points
            .iter()
            .map(|p| [x(p[0] * scale), y(p[1] * scale)])
            .collect();
        edge_marks(
            &mut scene,
            Layer::edge(&edge.label, active),
            &points,
            width,
            arrow,
        );
    }
    if input.detailed {
        return scene;
    }
    let one = 1.;
    let text_bars = scale >= TEXT_BAR_SCALE;
    for index in graph.visible_nodes(low, high) {
        let node = &graph.nodes[index];
        let origin = [node.origin[0] * scale, node.origin[1] * scale];
        let (left, top) = (x(origin[0]), y(origin[1]));
        let right = x(origin[0] + node.size[0] * scale);
        let bottom = y(origin[1] + node.size[1] * scale);
        let width = right - left;
        // Row from layout y0 to y1, as `[x, y, width, height]`.
        let row = |y0: f32, y1: f32| {
            let (a, b) = (y(origin[1] + y0 * scale), y(origin[1] + y1 * scale));
            [left, a, width, b - a]
        };
        // Bar that represents `columns` characters of text, starting at `column` in `row`.
        let bar = |row: Box4, column: f32, columns: f32| {
            let height = (row[3] * 0.3).max(one).round();
            [
                left + ((8. + column * CHARACTER_WIDTH) * scale * device).round(),
                row[1] + ((row[3] - height) / 2.).round(),
                (columns * CHARACTER_WIDTH * scale * device)
                    .round()
                    .max(one),
                height,
            ]
        };
        let frame = [left, top, width, bottom - top];
        let radius = 2. * device;
        scene.fill(Layer::Block, frame, radius);
        let header = row(0., BLOCK_HEADER_HEIGHT);
        scene.fill(Layer::Header, header, radius);
        if text_bars {
            // Heading text is 12 pixels and row text is 14, so the bar is scaled by 12/14.
            scene.fill(
                Layer::Title,
                bar(header, 0., node.title.chars().count() as f32 * 12. / 14.),
                radius,
            );
            if let Some(comment) = &node.function_comment {
                let row = row(
                    BLOCK_HEADER_HEIGHT,
                    BLOCK_HEADER_HEIGHT + INSTRUCTION_HEIGHT,
                );
                scene.fill(
                    Layer::Comment,
                    bar(row, 0., comment.chars().count() as f32),
                    radius,
                );
            }
        }
        let text_column = graph.address_digits as f32 + 12. / CHARACTER_WIDTH;
        if text_bars || selected_block == Some(node.start) {
            // Rows within two world pixels of the area's edges count as visible to allow for
            // rounding.
            let lines = node.visible_lines(
                (area[1] - origin[1] - 2.) / scale,
                (area[3] - origin[1] + 2.) / scale,
            );
            for line in lines {
                let instruction = &input.program.instructions[line.index];
                if text_bars && let Some(label) = &line.label {
                    let row = row(line.offset - INSTRUCTION_HEIGHT, line.offset);
                    scene.fill(
                        Layer::Label,
                        bar(row, 0., label.chars().count() as f32 + 1.),
                        radius,
                    );
                }
                let row = row(line.offset, line.offset + INSTRUCTION_HEIGHT);
                let selected = selected(
                    input.selection,
                    input.cursor,
                    instruction.address,
                    instruction.bytes.len(),
                );
                if selected {
                    scene.fill(Layer::Selection, row, radius);
                }
                if !text_bars {
                    continue;
                }
                let address = if selected {
                    Layer::AddressSelected
                } else {
                    Layer::Address
                };
                scene.fill(address, bar(row, 0., graph.address_digits as f32), radius);
                for (columns, kind) in words(&line.assembly) {
                    let layer = kind.map_or(Layer::Text, |kind| Layer::Kind(kind as usize));
                    let bar = bar(
                        row,
                        text_column + columns.start as f32,
                        columns.len() as f32,
                    );
                    scene.fill(layer, bar, radius);
                }
            }
        }
        // The rule under the heading is one device pixel tall.
        scene.fill(
            Layer::Rule,
            [left, header[1] + header[3] - one, width, one],
            0.,
        );
        let border = if selected_block == Some(node.start) {
            Layer::BorderSelected
        } else {
            Layer::Border
        };
        let line = device.round().max(one);
        scene.layers[border.index()]
            .outlines
            .push((frame, radius, line));
    }
    scene
}

/// Adds the route of one edge to `scene`.
///
/// Axis-aligned segments are painted as rectangles. The arrowheads and any slanted segments are
/// painted as paths.
fn edge_marks(scene: &mut Scene, layer: Layer, points: &[[f32; 2]], width: f32, arrow: f32) {
    let half = width / 2.;
    let marks = &mut scene.layers[layer.index()];
    for pair in points.windows(2) {
        let ([ax, ay], [bx, by]) = (pair[0], pair[1]);
        if (ax - bx).abs() < 0.01 {
            let left = (ax - half).round();
            let (top, bottom) = ((ay.min(by) - half).round(), (ay.max(by) + half).round());
            marks.fills.push(([left, top, width, bottom - top], 0.));
        } else if (ay - by).abs() < 0.01 {
            let top = (ay - half).round();
            let (left, right) = ((ax.min(bx) - half).round(), (ax.max(bx) + half).round());
            marks.fills.push(([left, top, right - left, width], 0.));
        } else {
            stroke(&mut marks.path, [ax, ay], [bx, by], width);
        }
    }
    if let Some(&[tx, ty]) = points.last() {
        let tip = [tx, ty];
        stroke(&mut marks.path, [tx - arrow, ty - arrow * 1.6], tip, width);
        stroke(&mut marks.path, [tx + arrow, ty - arrow * 1.6], tip, width);
    }
}

/// Adds the line from `a` to `b` to `path` as a filled outline that is `width` wide.
fn stroke(path: &mut BezPath, a: [f32; 2], b: [f32; 2], width: f32) {
    let (a, b) = (
        Point::new(f64::from(a[0]), f64::from(a[1])),
        Point::new(f64::from(b[0]), f64::from(b[1])),
    );
    let along = b - a;
    let length = along.hypot();
    if length < 1e-3 {
        return;
    }
    let normal = Vec2::new(-along.y, along.x) * (f64::from(width) / 2. / length);
    path.move_to(a + normal);
    path.line_to(b + normal);
    path.line_to(b - normal);
    path.line_to(a - normal);
    path.close_path();
}

/// Returns the words of `line`, each with its column range and the token kind where it starts.
///
/// A word is a run of characters that are not whitespace. Column ranges count characters, not
/// bytes.
pub fn words(line: &Line) -> impl Iterator<Item = (Range<usize>, Option<Kind>)> + '_ {
    let mut tokens = line.tokens.iter().peekable();
    let mut characters = line.text.char_indices().enumerate().peekable();
    std::iter::from_fn(move || {
        while characters
            .next_if(|(_, (_, c))| c.is_whitespace())
            .is_some()
        {}
        let (start, (byte, _)) = characters.next()?;
        let mut end = start + 1;
        while characters
            .next_if(|(_, (_, c))| !c.is_whitespace())
            .is_some()
        {
            end += 1;
        }
        while tokens.next_if(|(range, _)| range.end <= byte).is_some() {}
        let kind = tokens
            .peek()
            .filter(|(range, _)| range.start <= byte)
            .map(|(_, kind)| *kind);
        Some((start..end, kind))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_carry_the_kind_of_token_they_start_in() {
        let line = Line {
            text: "mov  eax, [rbx+0x8]  ; é note".into(),
            tokens: vec![
                (0..3, Kind::Mnemonic),
                (5..8, Kind::Register),
                (10..11, Kind::Punctuation),
                (21..34, Kind::Comment),
            ],
        };
        let found: Vec<_> = words(&line).collect();
        assert_eq!(
            found,
            [
                (0..3, Some(Kind::Mnemonic)),
                (5..9, Some(Kind::Register)),
                (10..19, Some(Kind::Punctuation)),
                (21..22, Some(Kind::Comment)),
                // Columns count characters, not bytes.
                (23..24, Some(Kind::Comment)),
                (25..29, Some(Kind::Comment)),
            ]
        );
        let blank = Line {
            text: "   ".into(),
            tokens: vec![],
        };
        assert_eq!(words(&blank).count(), 0);
    }

    #[test]
    fn layers_are_numbered_once() {
        let all = [
            Layer::Edge,
            Layer::EdgeTrue,
            Layer::EdgeFalse,
            Layer::EdgeActive,
            Layer::EdgeTrueActive,
            Layer::EdgeFalseActive,
            Layer::Block,
            Layer::Header,
            Layer::Title,
            Layer::Comment,
            Layer::Label,
            Layer::Selection,
            Layer::Address,
            Layer::AddressSelected,
            Layer::Text,
        ];
        let mut seen: Vec<usize> = all.iter().map(|l| l.index()).collect();
        seen.extend((0..KINDS.len()).map(|k| Layer::Kind(k).index()));
        seen.extend([Layer::Rule, Layer::Border, Layer::BorderSelected].map(Layer::index));
        assert_eq!(seen, (0..LAYERS).collect::<Vec<_>>());
    }

    #[test]
    fn sketches_paint_every_block_and_edge_in_the_area() {
        let program = kirin_core::program::sample();
        let graph = Graph::layout(&program, &program.functions[0]);
        let selection = Selection::Object(program.location(0x1000));
        let input = Input {
            graph: &graph,
            program: &program,
            selection: &selection,
            cursor: 0x1000,
            scale: 0.2,
            device: 1.5,
            area: [-100., -100., 2000., 2000.],
            detailed: false,
        };
        let scene = build(&input);
        let blocks = &scene.layers[Layer::Block.index()].fills;
        assert_eq!(blocks.len(), graph.nodes.len());
        assert!(
            blocks
                .iter()
                .all(|(r, _)| r.iter().all(|v| v.fract() == 0.))
        );
        let borders = scene.layers[Layer::Border.index()].outlines.len()
            + scene.layers[Layer::BorderSelected.index()].outlines.len();
        assert_eq!(borders, graph.nodes.len());
        assert!(!scene.layers[Layer::Selection.index()].fills.is_empty());
        let detailed = build(&Input {
            detailed: true,
            ..input
        });
        assert!(detailed.layers[Layer::Block.index()].fills.is_empty());
        let edges: usize = (0..6).map(|l| detailed.layers[l].fills.len()).sum();
        assert!(edges >= graph.edges.len() || graph.edges.is_empty());
        let far = build(&Input {
            scale: TEXT_BAR_SCALE * 0.5,
            ..input
        });
        assert_eq!(far.layers[Layer::Block.index()].fills.len(), graph.nodes.len());
        assert!(far.layers[Layer::Title.index()].fills.is_empty());
        assert!(far.layers[Layer::Address.index()].fills.is_empty());
        assert!(far.layers[Layer::AddressSelected.index()].fills.is_empty());
        assert!(far.layers[Layer::Text.index()].fills.is_empty());
        assert!(
            (0..KINDS.len()).all(|k| far.layers[Layer::Kind(k).index()].fills.is_empty())
        );
    }
}
