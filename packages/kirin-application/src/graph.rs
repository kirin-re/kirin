//! Deterministic graph geometry, independent of the windowing system.
use kirin_domain::program::{Function, Program};
use std::collections::{BTreeMap, VecDeque};

pub const BLOCK_HEADER_HEIGHT: f32 = 36.;
pub const INSTRUCTION_HEIGHT: f32 = 24.;

#[derive(Clone, Debug)]
pub struct Node {
    pub start: u64,
    pub end: u64,
    pub origin: [f32; 2],
    pub size: [f32; 2],
    pub lines: Vec<InstructionLine>,
    pub function_comment: Option<String>,
}
#[derive(Clone, Debug)]
pub struct InstructionLine {
    pub index: usize,
    /// Vertical offset of the instruction, after its optional label.
    pub offset: f32,
    pub label: Option<String>,
    pub assembly: crate::assembly::Line,
}
impl Node {
    pub fn center(&self) -> [f32; 2] {
        [
            self.origin[0] + self.size[0] / 2.,
            self.origin[1] + self.size[1] / 2.,
        ]
    }
}
#[derive(Clone, Debug)]
pub struct Edge {
    pub source: u64,
    pub destination: u64,
    pub label: String,
    pub points: Vec<[f32; 2]>,
}
#[derive(Clone, Debug)]
pub struct Graph {
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    pub size: [f32; 2],
}
impl Graph {
    pub fn layout(program: &Program, function: &Function) -> Self {
        Self::layout_with_knowledge(program, function, None)
    }
    pub fn layout_with_knowledge(
        program: &Program,
        function: &Function,
        knowledge: Option<&crate::knowledge::Knowledge>,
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
        let mut ranks = vec![None; function.blocks.len()];
        let mut next_rank = 0;
        for root in 0..ranks.len() {
            if ranks[root].is_some() {
                continue;
            }
            ranks[root] = Some(next_rank);
            let mut queue = VecDeque::from([root]);
            while let Some(index) = queue.pop_front() {
                let rank = ranks[index].unwrap();
                next_rank = next_rank.max(rank + 1);
                for edge in &function.blocks[index].edges {
                    if let Some(&target) = indices.get(&edge.destination)
                        && ranks[target].is_none()
                    {
                        ranks[target] = Some(rank + 1);
                        queue.push_back(target);
                    }
                }
            }
        }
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
                let lines: Vec<_> = (begin..end)
                    .map(|index| {
                        let instruction = &program.instructions[index];
                        let label = (instruction.address != block.start)
                            .then(|| crate::symbols::name(program, knowledge, instruction.address))
                            .flatten()
                            .map(str::to_owned);
                        if label.is_some() {
                            height += INSTRUCTION_HEIGHT;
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
                        InstructionLine {
                            index,
                            offset,
                            label,
                            assembly,
                        }
                    })
                    .collect();
                let width = lines
                    .iter()
                    .map(|line| {
                        (address_digits + 4 + line.assembly.text.chars().count()).max(
                            line.label
                                .as_ref()
                                .map_or(0, |label| label.chars().count() + 1),
                        )
                    })
                    .chain(
                        crate::symbols::name(program, knowledge, block.start)
                            .map(|name| name.chars().count() + address_digits + 6),
                    )
                    .chain(
                        function_comment
                            .as_ref()
                            .map(|text| crate::linear::columns(text)),
                    )
                    .max()
                    .unwrap_or(30) as f32
                    * 8.5
                    + 24.;
                Node {
                    start: block.start,
                    end: block.end,
                    origin: [0.; 2],
                    size: [width.max(280.), height],
                    lines,
                    function_comment,
                }
            })
            .collect();
        let mut rows: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (index, rank) in ranks.into_iter().enumerate() {
            rows.entry(rank.unwrap()).or_default().push(index);
        }
        let mut size = [48., 48.];
        for row in rows.values() {
            let mut x = 24.;
            let height = row.iter().map(|&i| nodes[i].size[1]).fold(0., f32::max);
            for &index in row {
                nodes[index].origin = [x, size[1]];
                x += nodes[index].size[0] + 72.;
            }
            size[0] = size[0].max(x);
            size[1] += height + 100.;
        }
        let mut edges = Vec::new();
        let mut outer_lane = 0;
        for (index, block) in function.blocks.iter().enumerate() {
            let mut outgoing: Vec<_> = block.edges.iter().collect();
            outgoing.sort_by(|a, b| {
                let x = |address| {
                    indices
                        .get(&address)
                        .map(|&i| nodes[i].center()[0])
                        .unwrap_or(f32::MAX)
                };
                x(a.destination).total_cmp(&x(b.destination))
            });
            for (ordinal, edge) in outgoing.iter().enumerate() {
                let Some(&target) = indices.get(&edge.destination) else {
                    continue;
                };
                let a = &nodes[index];
                let b = &nodes[target];
                let start = [
                    a.origin[0] + a.size[0] * (ordinal + 1) as f32 / (block.edges.len() + 1) as f32,
                    a.origin[1] + a.size[1],
                ];
                let end = [b.center()[0], b.origin[1]];
                let points = if end[1] > start[1] {
                    let mid = (start[1] + end[1]) / 2.;
                    vec![start, [start[0], mid], [end[0], mid], end]
                } else {
                    let lane = size[0] + 20. * outer_lane as f32;
                    outer_lane += 1;
                    vec![
                        start,
                        [start[0], start[1] + 24.],
                        [lane, start[1] + 24.],
                        [lane, end[1] - 24.],
                        [end[0], end[1] - 24.],
                        end,
                    ]
                };
                edges.push(Edge {
                    source: block.start,
                    destination: edge.destination,
                    label: edge.label.clone(),
                    points,
                });
            }
        }
        for edge in &edges {
            for point in &edge.points {
                size[0] = size[0].max(point[0] + 24.);
            }
        }
        Self { nodes, edges, size }
    }
    pub fn node_at(&self, address: u64) -> Option<&Node> {
        self.nodes
            .iter()
            .find(|n| n.start <= address && address < n.end)
    }
    pub fn fit(&self, viewport: [f32; 2]) -> ([f32; 2], f32) {
        (
            [self.size[0] / 2., self.size[1] / 2.],
            (viewport[0] / self.size[0])
                .min(viewport[1] / self.size[1])
                .clamp(0.15, 1.),
        )
    }

    /// Reveal an instruction with minimal pan, preserving zoom and visible context.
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
            // If a row exceeds the viewport, prioritize its address and beginning.
            let end = origin[axis] + size[axis].min(half * 2.);
            center[axis] = center[axis].clamp(end - half, origin[axis] + half);
        }
        center
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn annotations_expand_geometry_and_reveal_interior_instruction_bytes() {
        use crate::knowledge::{Knowledge, Property};
        let program = kirin_domain::program::sample();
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
        let program = kirin_domain::program::sample();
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
        let mut program = kirin_domain::program::sample();
        let function = &mut program.functions[0];
        let start = function.blocks[0].start;
        function
            .blocks
            .last_mut()
            .unwrap()
            .edges
            .push(kirin_domain::program::Edge {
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
