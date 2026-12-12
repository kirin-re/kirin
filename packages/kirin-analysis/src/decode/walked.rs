//! Code reached by the reference walk.
//!
//! A decoding job keeps the code that the engine's reference walk decoded in its range.
//!
//! The walk follows control flow and reads jump tables across the whole program. A job lifts the
//! instructions that the walk found, which gives them their text and fields. Each run of contiguous
//! walked code is lifted as a window of its own, so that a lift stays in step with the walk even
//! where code and data mix. Each gap between runs is lifted with the run before it, because the
//! listing shows the padding and unreached code in those gaps.

use super::flow;
use crate::references::WalkedCode;
use kirin_core::program::{Instruction, MemoryReference, Program, ReferenceKind};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
    sync::Arc,
};

/// Code that a job keeps from the walked code of its range.
pub(super) struct Reach {
    /// Kept instructions in address order.
    pub(super) instructions: Vec<Instruction>,

    /// Flow of each kept instruction keyed by address.
    pub(super) flows: BTreeMap<u64, flow::Flow>,

    /// Start and end of each function whose end is found from its flow.
    ///
    /// In an object, a function is listed only when nothing but filler follows its reachable code
    /// within its extent.
    pub(super) extents: Vec<(u64, u64)>,
    pub(super) notes: Vec<String>,
}

type Lifted = BTreeMap<u64, (Instruction, flow::Flow)>;

// A function extent in the range, or a stretch of the range between extents.
struct Segment {
    start: u64,
    end: u64,
    function: bool,
}

// Result of keeping the walked code of a segment.
struct Walk {
    // End of the reachable code, padding excluded.
    reach_end: u64,
    taken: BTreeSet<u64>,
    // Start and end of the data that the walked code of the segment reads (a literal pool, for
    // example). The end is that of the longest read from the start. Addresses that code only forms
    // are left out, because they may be code (e.g. the base of a computed jump).
    data: BTreeMap<u64, u64>,
}

impl Walk {
    // Returns `true` if `start..end` overlaps data that the walked code refers to.
    fn is_data(&self, start: u64, end: u64) -> bool {
        // A reference is at most `u8::MAX` bytes long. Only a reference that starts within that
        // distance can reach into the range.
        self.data
            .range(start.saturating_sub(u64::from(u8::MAX))..end)
            .any(|(_, data_end)| *data_end > start)
    }
}

// Adds what the walk found from a walked instruction to the instruction and its flow.
//
// Decoding reads only the addresses in the instruction's own operands. The walk also follows the
// values that earlier instructions set. It therefore adds the addresses that code forms in
// registers, the targets of literal pool words, and any target of a computed call or jump.
fn walked_references(
    program: &Program,
    instruction: &mut Instruction,
    flow: &mut flow::Flow,
    references: &[(u64, ReferenceKind)],
) {
    // Bit 0 of an ARM code address is set for Thumb, so the instruction is at the address with that
    // bit cleared.
    let code = |target: u64| {
        let target = if program.arm32() { target & !1 } else { target };
        program.mapped_end(target, true).map(|_| target)
    };
    let calls: Vec<u64> = references
        .iter()
        .filter(|(_, kind)| *kind == ReferenceKind::Call)
        .filter_map(|(target, _)| code(*target))
        .collect();
    let jumps: Vec<u64> = references
        .iter()
        .filter(|(_, kind)| *kind == ReferenceKind::Branch)
        .map(|(target, _)| *target)
        .collect();

    match (&*flow, calls.as_slice(), jumps.as_slice()) {
        (flow::Flow::Next, [target], _) if instruction.computed_call() => {
            *flow = flow::Flow::Call(*target);
            instruction.target = Some(*target);
        }
        (flow::Flow::Indirect, _, [target]) => match code(*target) {
            Some(target) => {
                *flow = flow::Flow::Jump(target);
                instruction.target = Some(target);
                instruction.reference_kind = ReferenceKind::Branch;
            }
            // A jump to an address outside the code is treated as a return. The jump of a PLT entry
            // through its import slot is one example.
            None => *flow = flow::Flow::Stop,
        },
        _ => {}
    }

    let memory = &mut instruction.memory_references;
    for &(address, kind) in references {
        if matches!(
            kind,
            ReferenceKind::Read | ReferenceKind::Write | ReferenceKind::Address
        ) && !memory
            .iter()
            .any(|r| r.address == address && r.kind == kind)
        {
            memory.push(MemoryReference {
                address,
                kind,
                size: 0,
            });
        }
    }
}

// Returns `true` for alignment padding, which is either filler or all zero bytes.
fn padding(instruction: &Instruction) -> bool {
    instruction.filler || instruction.bytes.iter().all(|byte| *byte == 0)
}

// Returns `true` if an instruction in `kept` overlaps `start..end`.
//
// Kept instructions do not overlap, so only the last one that starts before `end` can reach
// into the range.
fn overlaps(kept: &Lifted, start: u64, end: u64) -> bool {
    kept.range(..end)
        .next_back()
        .is_some_and(|(_, (i, _))| i.address + i.bytes.len() as u64 > start)
}

/// Returns the windows that a job lifts for `range`.
///
/// Each run of contiguous instructions in `code` starts a window, which ends where the next window
/// starts. The part of a window after its run contains padding and unreached code. A window also
/// starts at a function whose instruction-set mode differs from the code before it.
pub(super) fn windows(program: &Program, range: Range<u64>, code: &WalkedCode) -> Vec<Range<u64>> {
    let mut starts = BTreeSet::from([range.start]);
    starts.extend(program.functions.iter().map(|f| f.start).filter(|start| {
        *start > range.start
            && *start < range.end
            && super::isa::at(program, *start) != super::isa::at(program, start - 1)
    }));
    let mut run_end = None;
    for (address, length) in code.instructions(range.clone()) {
        if run_end != Some(address) {
            starts.insert(address);
        }
        run_end = Some(address + u64::from(length));
    }
    starts
        .iter()
        .zip(starts.iter().skip(1).chain([&range.end]))
        .map(|(start, end)| *start..*end)
        .collect()
}

/// Returns the instructions, flows, and function extents that the job keeps for `range`.
///
/// The walked code comes from `code`, and `linear` contains the lifted windows of the range. In an
/// object, the linear decode is kept for any function or other stretch that the walk did not reach.
/// This includes code outside every function extent. In a raw image, only the code that the walk
/// decoded is kept.
pub(super) fn select(
    program: &Program,
    range: Range<u64>,
    linear: &[(Instruction, flow::Flow)],
    code: &WalkedCode,
) -> Reach {
    let raw = program.raw_image.is_some();
    let mut selection = Selection {
        program,
        linear,
        code,
        lifted: linear
            .iter()
            .map(|(i, f)| (i.address, (i.clone(), f.clone())))
            .collect(),
        kept: BTreeMap::new(),
        notes: Vec::new(),
        mismatched: 0,
    };
    let mut extents = Vec::new();

    for segment in segments(program, &range) {
        if code
            .instructions(segment.start..segment.end)
            .next()
            .is_none()
        {
            // Only reachable code is kept for a raw image. For an object, the linear decode of what
            // the walk did not reach is kept as well.
            if !raw {
                let unreached: Vec<_> = selection.linear_in(&segment).cloned().collect();
                selection
                    .kept
                    .extend(unreached.into_iter().map(|(i, f)| (i.address, (i, f))));
            }
            continue;
        }
        let mut walk = selection.keep_walked(&segment);

        // For a function with a computed jump that the walk did not resolve, the linear decode of
        // its extent is kept around the walked code. The walk may not have reached every case.
        let unresolved = selection
            .kept
            .range(segment.start..segment.end)
            .any(|(_, (_, flow))| matches!(flow, flow::Flow::Indirect));
        if segment.function && unresolved && !raw {
            selection.keep_linear_around(&segment, &mut walk);
        }

        let trailing_padding = selection.keep_padding(&segment, &walk);
        if segment.function && (trailing_padding || raw) && walk.reach_end > segment.start {
            extents.push((segment.start, walk.reach_end));
        }
    }

    let Selection {
        kept,
        mut notes,
        mismatched,
        ..
    } = selection;
    if mismatched > 0 {
        notes.push(format!(
            "{mismatched} instructions the reference walk decoded in 0x{:x}-0x{:x} did not \
             decode the same way",
            range.start, range.end
        ));
    }
    let (instructions, flows) = kept
        .into_values()
        .map(|(instruction, flow)| {
            let address = instruction.address;
            (instruction, (address, flow))
        })
        .unzip();
    Reach {
        instructions,
        flows,
        extents,
        notes,
    }
}

// Splits `range` into function extents and the stretches between them.
//
// In a raw image, the functions are the entries of the walk. Each function segment extends to the
// next entry. The end of the function is then found from its flow.
fn segments(program: &Program, range: &Range<u64>) -> Vec<Segment> {
    let mut segments = Vec::new();
    if program.raw_image.is_some() {
        let starts: Vec<u64> = program
            .functions
            .iter()
            .map(|f| f.start)
            .filter(|start| range.contains(start))
            .chain(std::iter::once(range.start))
            .collect::<BTreeSet<u64>>()
            .into_iter()
            .collect();
        for (index, &start) in starts.iter().enumerate() {
            segments.push(Segment {
                start,
                end: starts.get(index + 1).copied().unwrap_or(range.end),
                // The code of a seed belongs to no function.
                function: program
                    .functions
                    .binary_search_by_key(&start, |f| f.start)
                    .is_ok(),
            });
        }
        return segments;
    }

    let mut cursor = range.start;
    for function in program
        .functions
        .iter()
        .filter(|f| f.start < range.end && f.end > range.start)
    {
        let start = function.start.max(range.start);
        if start > cursor {
            segments.push(Segment {
                start: cursor,
                end: start,
                function: false,
            });
        }
        let end = function.end.min(range.end);
        segments.push(Segment {
            start,
            end,
            function: true,
        });
        cursor = cursor.max(end);
    }
    if cursor < range.end {
        segments.push(Segment {
            start: cursor,
            end: range.end,
            function: false,
        });
    }
    segments
}

// State of a single `select` call. All of its segments use the same state.
struct Selection<'a> {
    program: &'a Program,
    linear: &'a [(Instruction, flow::Flow)],
    code: &'a WalkedCode,
    lifted: Lifted,
    kept: Lifted,
    notes: Vec<String>,
    mismatched: usize,
}

impl<'a> Selection<'a> {
    // Returns the linear instructions that lie wholly in `segment`.
    fn linear_in(&self, segment: &Segment) -> impl Iterator<Item = &'a (Instruction, flow::Flow)> {
        let linear = self.linear;
        let end = segment.end;
        let first = linear.partition_point(|(i, _)| i.address < segment.start);
        linear[first..]
            .iter()
            .take_while(move |(i, _)| i.address + i.bytes.len() as u64 <= end)
    }

    // Keeps the instructions that the walk decoded in `segment`.
    fn keep_walked(&mut self, segment: &Segment) -> Walk {
        let mut walk = Walk {
            reach_end: segment.start,
            taken: BTreeSet::new(),
            data: BTreeMap::new(),
        };
        let walked: Vec<(u64, u32)> = self.code.instructions(segment.start..segment.end).collect();
        for (address, length) in walked {
            let Some((instruction, flow)) = self.lifted.get(&address) else {
                self.mismatched += 1;
                continue;
            };
            if instruction.bytes.len() != length as usize
                || overlaps(&self.kept, address, address + u64::from(length))
            {
                self.mismatched += 1;
                continue;
            }
            let mut instruction = instruction.clone();
            let flow = match (flow, self.code.table(address)) {
                // A table without cases does not resolve the jump.
                (flow::Flow::Indirect, Some(cases)) if !cases.is_empty() => {
                    flow::Flow::Table(Arc::new(flow::Table {
                        targets: cases.to_vec(),
                    }))
                }
                (flow, _) => {
                    let mut flow = flow.clone();
                    walked_references(
                        self.program,
                        &mut instruction,
                        &mut flow,
                        self.code.references(address),
                    );
                    flow
                }
            };
            // The walk cannot tell which calls return, so it falls through into the padding
            // after a call to `abort`. Padding does not extend the function.
            if !padding(&instruction) {
                walk.reach_end = walk.reach_end.max(address + u64::from(length));
            }
            walk.taken.insert(address);
            self.kept.insert(address, (instruction, flow));
        }
        for reference in self
            .kept
            .range(segment.start..segment.end)
            .flat_map(|(_, (instruction, _))| instruction.memory_references.iter())
            .filter(|r| r.kind == ReferenceKind::Read)
            .filter(|r| (segment.start..segment.end).contains(&r.address))
        {
            let end = reference.address + u64::from(reference.size.max(1));
            let longest = walk.data.entry(reference.address).or_default();
            *longest = (*longest).max(end);
        }
        walk
    }

    // Keeps each linear instruction of `segment` that overlaps neither kept code nor walked
    // data.
    //
    // Instructions kept this way count as reachable code, so they can extend the function.
    fn keep_linear_around(&mut self, segment: &Segment, walk: &mut Walk) {
        let linear: Vec<_> = self.linear_in(segment).collect();
        for (instruction, flow) in linear {
            let end = instruction.address + instruction.bytes.len() as u64;
            if !overlaps(&self.kept, instruction.address, end)
                && !walk.is_data(instruction.address, end)
            {
                if !padding(instruction) {
                    walk.reach_end = walk.reach_end.max(end);
                }
                walk.taken.insert(instruction.address);
                self.kept
                    .insert(instruction.address, (instruction.clone(), flow.clone()));
            }
        }
    }

    // Keeps the padding in `segment` that extends to the end of the segment or into kept code.
    // Returns `true` if only filler follows the reachable code.
    //
    // Padding that the walk never reaches is still shown in the listing. Padding that leads into
    // unreached code is left undecoded with that code.
    fn keep_padding(&mut self, segment: &Segment, walk: &Walk) -> bool {
        let mut trailing_padding = true;
        let candidates: Vec<_> = self
            .linear_in(segment)
            .filter(|(instruction, _)| !walk.taken.contains(&instruction.address))
            .collect();
        for (instruction, flow) in candidates.into_iter().rev() {
            let next = instruction.address + instruction.bytes.len() as u64;
            if overlaps(&self.kept, instruction.address, next) {
                continue;
            }
            // Zero words are shown as padding but may be data. They do not count as filler, so the
            // function keeps its whole extent.
            if !instruction.filler
                && instruction.address >= walk.reach_end
                && !walk.is_data(instruction.address, next)
            {
                trailing_padding = false;
            }
            if padding(instruction) && (next >= segment.end || self.kept.contains_key(&next)) {
                self.kept
                    .insert(instruction.address, (instruction.clone(), flow.clone()));
            }
        }
        trailing_padding
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kirin_core::program::WalkedInstruction;

    #[test]
    fn windows_start_at_each_walked_run() {
        let program = kirin_core::program::sample();
        let start = program.functions[0].start;
        let second = program.functions[1].start;
        let mut code = WalkedCode::default();
        let walked = |address, length| WalkedInstruction { address, length };
        code.add(&mut crate::references::Walked {
            references: vec![],
            complete: false,
            entries: vec![],
            // One run crosses the second function start, which is in the same mode. A second run
            // follows after a gap of two bytes.
            instructions: vec![
                walked(second - 2, 2),
                walked(second, 1),
                walked(second + 3, 2),
            ],
            tables: vec![],
        });

        assert_eq!(
            windows(&program, start..second + 8, &code),
            vec![
                start..second - 2,
                second - 2..second + 3,
                second + 3..second + 8
            ]
        );
    }

    #[test]
    fn a_function_with_an_unread_jump_keeps_the_extent_of_its_linear_code() {
        let program = kirin_core::program::sample();
        let main = &program.functions[0];
        let jump = 0x1007;
        let linear: Vec<_> = program
            .instructions
            .iter()
            .filter(|i| (main.start..main.end).contains(&i.address))
            .map(|i| {
                let flow = if i.address == jump {
                    flow::Flow::Indirect
                } else {
                    flow::Flow::Next
                };
                (i.clone(), flow)
            })
            .collect();
        // The walk stops at the computed jump, whose table it could not read.
        let mut code = WalkedCode::default();
        code.add(&mut crate::references::Walked {
            references: vec![],
            complete: false,
            entries: vec![],
            instructions: linear
                .iter()
                .take_while(|(i, _)| i.address <= jump)
                .map(|(i, _)| WalkedInstruction {
                    address: i.address,
                    length: i.bytes.len() as u32,
                })
                .collect(),
            tables: vec![],
        });

        let reach = select(&program, main.start..main.end, &linear, &code);
        assert_eq!(reach.instructions.len(), linear.len());
        assert_eq!(reach.extents, vec![(main.start, main.end)]);
    }
}
