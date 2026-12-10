//! Keeps the code of a range that the engine's reference walk decoded.
//!
//! The walk follows control flow and reads jump tables over the whole program, so a job
//! only lifts the instructions the walk found, for their text and fields. Linear lifting
//! of the job supplies most of them. Where it fell out of step, such as after a jump table,
//! the job lifts again from the instruction the walk decoded there.

use super::flow;
use crate::{Result, references::WalkedCode};
use kirin_core::program::{Instruction, Program};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
    sync::Arc,
};

/// Code a job keeps, with what it learned about the functions in its range.
pub(super) struct Reach {
    pub(super) instructions: Vec<Instruction>,
    pub(super) flows: BTreeMap<u64, flow::Flow>,

    /// Functions whose code is fully known, with the end of their reachable code.
    ///
    /// In an object, only functions followed by nothing but filler up to the end of their
    /// extent are listed.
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

// What keeping the walked code of a segment found.
struct Walk {
    // End of the reachable code, padding excluded.
    reach_end: u64,
    taken: BTreeSet<u64>,
    // If true, the segment has a computed jump that Kirin's table reader cannot resolve.
    unresolved: bool,
}

// Returns `true` for alignment filler, which the walk never reaches but the listing shows.
fn padding(instruction: &Instruction) -> bool {
    instruction.filler || instruction.bytes.iter().all(|byte| *byte == 0)
}

// Returns `true` if an instruction in `kept` overlaps `start..end`.
//
// Kept instructions never overlap one another, so only the last one starting before `end`
// can reach into the range.
fn overlaps(kept: &Lifted, start: u64, end: u64) -> bool {
    kept.range(..end)
        .next_back()
        .is_some_and(|(_, (i, _))| i.address + i.bytes.len() as u64 > start)
}

/// Keeps the instructions of `range` that `code` holds, lifting from `linear` or, where
/// `linear` has no instruction at an address the walk decoded, from `resume`.
///
/// In an object, a function the walk did not reach keeps the linear decode of its extent,
/// as does code outside every function extent. A raw image keeps only the code the walk
/// decoded.
pub(super) fn select(
    program: &Program,
    range: Range<u64>,
    linear: &[(Instruction, flow::Flow)],
    code: &WalkedCode,
    resume: impl FnMut(u64, Option<&str>) -> Result<Option<Vec<(Instruction, flow::Flow)>>>,
) -> Result<Reach> {
    let raw = program.raw_image.is_some();
    let mut selection = Selection {
        program,
        linear,
        code,
        resume,
        lifted: BTreeMap::from([(
            super::isa::at(program, range.start),
            linear
                .iter()
                .map(|(i, f)| (i.address, (i.clone(), f.clone())))
                .collect(),
        )]),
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
            // A raw image keeps only reachable code, while an object keeps the linear
            // decode of what the walk did not reach.
            if !raw {
                let unreached: Vec<_> = selection.linear_in(&segment).cloned().collect();
                selection
                    .kept
                    .extend(unreached.into_iter().map(|(i, f)| (i.address, (i, f))));
            }
            continue;
        }
        let mut walk = selection.keep_walked(&segment)?;

        // Kirin's reader resolves fewer tables than the walk, but the walk can read only part
        // of a table. A function with a computed jump that Kirin's reader cannot resolve
        // keeps the linear decode of its extent around the code the walk decoded.
        walk.unresolved |= selection
            .kept
            .range(segment.start..segment.end)
            .any(|(_, (_, flow))| matches!(flow, flow::Flow::Indirect));
        if segment.function && walk.unresolved && !raw {
            selection.keep_linear_around(&segment, &mut walk.taken);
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
    Ok(Reach {
        instructions,
        flows,
        extents,
        notes,
    })
}

// Splits `range` into function extents and the stretches between them.
//
// In a raw image, where the functions are the entries of the walk, each function reaches up
// to the next one and flow decides where it ends.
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

// State of a single `select` call, shared by its segments.
struct Selection<'a, R> {
    program: &'a Program,
    linear: &'a [(Instruction, flow::Flow)],
    code: &'a WalkedCode,
    resume: R,
    // Instructions lifted so far, by ISA mode.
    lifted: BTreeMap<Option<String>, Lifted>,
    kept: Lifted,
    notes: Vec<String>,
    mismatched: usize,
}

impl<'a, R> Selection<'a, R>
where
    R: FnMut(u64, Option<&str>) -> Result<Option<Vec<(Instruction, flow::Flow)>>>,
{
    // Returns the linear instructions that lie wholly in `segment`.
    fn linear_in(&self, segment: &Segment) -> impl Iterator<Item = &'a (Instruction, flow::Flow)> {
        let linear = self.linear;
        let end = segment.end;
        let first = linear.partition_point(|(i, _)| i.address < segment.start);
        linear[first..]
            .iter()
            .take_while(move |(i, _)| i.address + i.bytes.len() as u64 <= end)
    }

    // Keeps the instructions the walk decoded in `segment`, lifting again where needed.
    fn keep_walked(&mut self, segment: &Segment) -> Result<Walk> {
        let isa = super::isa::at(self.program, segment.start);
        let mut walk = Walk {
            reach_end: segment.start,
            taken: BTreeSet::new(),
            unresolved: false,
        };
        // Past the resume budget, the function keeps only what is already lifted.
        let mut exhausted = false;
        let walked: Vec<(u64, u32)> = self.code.instructions(segment.start..segment.end).collect();
        for (address, length) in walked {
            let present = self
                .lifted
                .get(&isa)
                .is_some_and(|decoded| decoded.contains_key(&address));
            if !present && !exhausted {
                match (self.resume)(address, isa.as_deref())? {
                    Some(resumed) => self
                        .lifted
                        .entry(isa.clone())
                        .or_default()
                        .extend(resumed.into_iter().map(|(i, f)| (i.address, (i, f)))),
                    None => {
                        self.notes.push(format!(
                            "Decoding at 0x{address:x} ran out of budget; parts of the \
                             function after it stay undecoded"
                        ));
                        exhausted = true;
                    }
                }
            }
            if !present && exhausted {
                continue;
            }
            let Some((instruction, flow)) = self.lifted.get(&isa).and_then(|d| d.get(&address))
            else {
                self.mismatched += 1;
                continue;
            };
            if instruction.bytes.len() != length as usize
                || overlaps(&self.kept, address, address + u64::from(length))
            {
                self.mismatched += 1;
                continue;
            }
            walk.unresolved |= matches!(flow, flow::Flow::Indirect);
            let flow = match (flow, self.code.table(address)) {
                // A table without cases resolves nothing.
                (flow::Flow::Indirect, Some(cases)) if !cases.is_empty() => {
                    flow::Flow::Table(Arc::new(flow::Table {
                        targets: cases.to_vec(),
                    }))
                }
                (flow, _) => flow.clone(),
            };
            // The walk does not know which calls return, so it falls through into the
            // padding after a call to `abort`. Padding does not extend the function.
            if !padding(instruction) {
                walk.reach_end = walk.reach_end.max(address + u64::from(length));
            }
            walk.taken.insert(address);
            self.kept.insert(address, (instruction.clone(), flow));
        }
        Ok(walk)
    }

    // Keeps the linear decode of `segment` wherever it does not overlap kept code.
    fn keep_linear_around(&mut self, segment: &Segment, taken: &mut BTreeSet<u64>) {
        let linear: Vec<_> = self.linear_in(segment).collect();
        for (instruction, flow) in linear {
            let end = instruction.address + instruction.bytes.len() as u64;
            if !overlaps(&self.kept, instruction.address, end) {
                taken.insert(instruction.address);
                self.kept
                    .insert(instruction.address, (instruction.clone(), flow.clone()));
            }
        }
    }

    // Keeps the padding of `segment` that leads into kept code, into more padding or out of
    // the segment, and returns `true` if only filler follows the reachable code.
    //
    // Padding the walk never reaches still shows in the listing. Filler such as `endbr64`
    // that leads into code nothing reached stays undecoded with that code.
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
            // Zero words show as padding but may be data, which keeps the function's extent.
            if !instruction.filler && instruction.address >= walk.reach_end {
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
