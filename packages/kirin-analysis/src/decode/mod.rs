//! Instruction decoding with the engine.
//!
//! Only the code reached by the engine's reference walk is kept.
//!
//! - `window` lifts ranges on a decode server, one window at a time.
//! - `pcode` reads the raw p-code of the instructions that a lift returns.
//! - `convert` turns lifted instructions into Kirin instructions.
//! - `filler` recognizes padding instructions from their p-code.
//! - `walked` selects the code that the reference walk decoded, together with the references and
//!   jump tables that the walk found.
//! - `flow` builds basic blocks from the control flow of decoded instructions.
//! - `session` runs the engine for background decoding jobs.
//! - `isa` chooses the instruction-set mode (e.g. ARM or Thumb) of the code to decode.

pub mod isa;

pub(crate) mod flow;

mod convert;
mod filler;
pub mod pcode;
mod session;
mod walked;
mod window;

pub use session::DecodeSession;

pub(crate) use convert::convert;
pub(crate) use window::lift;

use crate::{Cancellation, Engine, Error, Result};
use kirin_core::{
    note::{Note, Refusal},
    program::Program,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
    path::Path,
};

//
// MARK: Decoding
//

impl Engine {
    /// Returns the half-open code ranges reachable from `start` via control flow.
    ///
    /// Follows fall-through, jumps, and jump tables. The "Disassemble here" command uses this. The linear decode stops at the first data item or
    /// function start after `start`, at the end of the mapped memory, or 16 KiB after `start`. If
    /// `into_code` is false, it also stops at the next decoded instruction. A path ends at a return
    /// or at a computed jump without a known table. A call continues at the next instruction.
    pub fn reachable_code(
        &self,
        input: &Path,
        program: &Program,
        start: u64,
        into_code: bool,
        cancel: &Cancellation,
    ) -> Result<Vec<Range<u64>>> {
        let next_item = program
            .instructions
            .iter()
            .filter(|_| !into_code)
            .map(|i| i.address)
            .chain(program.data.iter().map(|d| d.address))
            .chain(program.functions.iter().map(|f| f.start))
            .filter(|address| *address > start)
            .min()
            .unwrap_or(u64::MAX);
        let end = program
            .mapped_end(start, false)
            .ok_or(Error::Refused(Refusal::Unmapped { address: start }))?
            .min(next_item)
            .min(start.saturating_add(16 * 1024));

        if program
            .analysis_exclusions
            .iter()
            .any(|range| range.start < end && start < range.end)
        {
            return Err(Error::Refused(Refusal::DisassemblyInChangedMapping));
        }
        crate::source::verify(input, program.source_identity(), cancel)?;
        let engine = crate::engine::input::decode_input(input, program, cancel)?;
        let isa = crate::decode::isa::at(program, start);
        let decoder = self.decoder(program, &engine, isa.as_deref());
        let Lifted { linear, .. } = self
            .linear(
                &decoder,
                program,
                std::slice::from_ref(&(start..end)),
                cancel,
                true,
            )?
            .pop()
            .expect("a linear decode answers each range it was asked for");
        let ranges = reachable(&linear, start);

        if ranges.is_empty() {
            return Err(Error::Refused(Refusal::NoInstructionAt { address: start }));
        }

        Ok(ranges)
    }

    /// Decodes each of `ranges` linearly into `program` without inferring function boundaries.
    ///
    /// The ranges of each instruction set are lifted in a single engine request. The program is
    /// checked once afterwards. Returns notes for the user. On an error, the caller discards
    /// `program`.
    ///
    /// # Errors
    ///
    /// - `Error::Refused` if a range is unmapped, overlaps defined data or changed mappings, or
    ///   splits an existing instruction.
    /// - `Error::Protocol` if two ranges overlap.
    pub fn decode_ranges(
        &self,
        input: &Path,
        program: &mut Program,
        ranges: &[Range<u64>],
        cancel: &Cancellation,
    ) -> Result<Vec<Note>> {
        if ranges.iter().any(|range| program.data_overlaps(range)) {
            return Err(Error::Refused(Refusal::OverlapsData));
        }
        let decoded = self.decode_linear(input, program, ranges, cancel, false)?;
        let notes = apply(program, decoded)?;
        program
            .check()
            .map_err(|error| Error::Protocol(error.into()))?;
        Ok(notes)
    }

    /// Decodes `requested` into `program` in place with the strategy in `mode`.
    ///
    /// If `verified` is true, the caller has already checked the source hash. Decoding then runs as
    /// background work and skips the final program check.
    ///
    /// # Errors
    ///
    /// - `Error::Refused` if the range is unmapped, overlaps defined data or changed mappings, or
    ///   splits an existing instruction.
    pub(crate) fn decode_range_mut(
        &self,
        input: &Path,
        program: &mut Program,
        requested: Range<u64>,
        cancel: &Cancellation,
        verified: bool,
        mode: Decoding<'_>,
    ) -> Result<Vec<Note>> {
        if program.data_overlaps(&requested) {
            return Err(Error::Refused(Refusal::OverlapsData));
        }
        let decoded = self.decode(input, program, requested, cancel, verified, mode)?;
        let notes = apply(program, vec![decoded])?;
        if !verified {
            program
                .check()
                .map_err(|error| Error::Protocol(error.into()))?;
        }
        Ok(notes)
    }

    /// Decodes `requested` from `program` with the strategy in `mode` and leaves `program`
    /// unchanged.
    ///
    /// [`apply`] adds the result to `program`. The caller removes data items in `requested` first.
    /// If `verified` is true, the caller has already checked the source hash.
    ///
    /// # Errors
    ///
    /// - `Error::Refused` if the range is unmapped, overlaps changed mappings, or splits an
    ///   existing instruction.
    pub(crate) fn decode(
        &self,
        input: &Path,
        program: &Program,
        requested: Range<u64>,
        cancel: &Cancellation,
        verified: bool,
        // Automatic decoding keeps the code that the reference walk decoded. Ranges that the user
        // chose are decoded linearly.
        mode: Decoding<'_>,
    ) -> Result<Decoded> {
        match mode {
            Decoding::Linear => Ok(self
                .decode_linear(
                    input,
                    program,
                    std::slice::from_ref(&requested),
                    cancel,
                    verified,
                )?
                .pop()
                .expect("a linear decode answers each range it was asked for")),
            Decoding::Walked(code) => {
                self.decode_walked(input, program, requested, cancel, verified, code)
            }
        }
    }

    // Decodes each of `ranges` linearly from `program` and leaves `program` unchanged. All ranges
    // of one instruction set go in a single engine request, because each request runs in a forked
    // child of the decode server.
    fn decode_linear(
        &self,
        input: &Path,
        program: &Program,
        ranges: &[Range<u64>],
        cancel: &Cancellation,
        verified: bool,
    ) -> Result<Vec<Decoded>> {
        for range in ranges {
            admit(program, range)?;
        }
        if !verified {
            verify(input, program, cancel)?;
        }
        let engine = crate::engine::input::decode_input(input, program, cancel)?;
        let mut sets: BTreeMap<Option<String>, Vec<Range<u64>>> = BTreeMap::new();
        for range in ranges {
            sets.entry(isa::at(program, range.start))
                .or_default()
                .push(range.clone());
        }

        let mut decoded = Vec::with_capacity(ranges.len());
        for (isa, ranges) in sets {
            let decoder = self.decoder(program, &engine, isa.as_deref());
            let lifted = self.linear(&decoder, program, &ranges, cancel, verified)?;
            for (lifted, requested) in lifted.into_iter().zip(ranges) {
                let Lifted { linear, notes } = lifted;
                let flows = linear.iter().map(|(i, f)| (i.address, f.clone())).collect();
                let instructions: Vec<_> = linear.into_iter().map(|(i, _)| i).collect();
                let replaced = instructions.first().map_or(requested.start, |i| i.address)
                    ..instructions
                        .last()
                        .map_or(requested.start, |i| i.address + i.bytes.len() as u64);
                let code = Decoded {
                    replaced,
                    instructions,
                    flows,
                    extents: vec![],
                    notes,
                };
                decoded.push(finish(program, &requested, code)?);
            }
        }

        if !verified {
            verify(input, program, cancel)?;
        }
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        Ok(decoded)
    }

    /// Lifts raw SLEIGH p-code for each address range in `ranges` without mutating `program`.
    ///
    /// Groups ranges by ISA mode and issues one lift request per ISA mode on the decode server.
    pub fn lift_pcode(
        &self,
        input: &Path,
        program: &Program,
        ranges: &[Range<u64>],
        cancel: &Cancellation,
    ) -> Result<pcode::LiftedPcode> {
        let mut by_isa: BTreeMap<Option<String>, Vec<Range<u64>>> = BTreeMap::new();
        for range in ranges {
            if range.end > range.start {
                admit(program, range)?;
                by_isa
                    .entry(isa::at(program, range.start))
                    .or_default()
                    .push(range.clone());
            }
        }
        if by_isa.is_empty() {
            return Ok(pcode::LiftedPcode::default());
        }
        let engine = crate::engine::input::decode_input(input, program, cancel)?;
        let mut out = pcode::LiftedPcode::default();
        for (isa, windows) in by_isa {
            if cancel.is_cancelled() {
                return Err(Error::Cancelled);
            }
            let decoder = self.decoder(program, &engine, isa.as_deref());
            for listing in window::lift(&decoder, &windows, cancel, true)? {
                out.registers.extend(listing.registers);
                for instr in listing.instructions {
                    let ops: Vec<_> = instr.ops.into_iter().map(pcode::Op::into_core).collect();
                    out.instructions
                        .insert(instr.address, std::sync::Arc::from(ops));
                }
            }
        }
        Ok(out)
    }

    // Decodes `requested` from `program` and leaves `program` unchanged. Only the code that the
    // reference walk decoded is kept.
    fn decode_walked(
        &self,
        input: &Path,
        program: &Program,
        requested: Range<u64>,
        cancel: &Cancellation,
        verified: bool,
        code: &crate::references::WalkedCode,
    ) -> Result<Decoded> {
        admit(program, &requested)?;
        if !verified {
            verify(input, program, cancel)?;
        }
        let engine = crate::engine::input::decode_input(input, program, cancel)?;
        let mut notes = Vec::new();

        // For a raw image, only the code decoded by the walk is kept along with its trailing padding,
        // so the window ends at the alignment gap after that code instead of running over data.
        let window = if program.raw_image.is_some() {
            let walked_end = code
                .instructions(requested.clone())
                .last()
                .map_or(requested.start, |(address, length)| {
                    address + u64::from(length)
                });
            requested.start..requested.end.min(walked_end.saturating_add(ALIGNMENT_GAP))
        } else {
            requested.clone()
        };
        let Lifted {
            linear,
            notes: lifted_notes,
        } = self.lift_walked(program, &engine, window, code, cancel, verified)?;
        notes.extend(lifted_notes);
        let reach = walked::select(program, requested.clone(), &linear, code);
        notes.extend(reach.notes);
        let decoded = finish(
            program,
            &requested,
            Decoded {
                replaced: requested.clone(),
                instructions: reach.instructions,
                flows: reach.flows,
                extents: reach.extents,
                notes,
            },
        )?;

        if !verified {
            verify(input, program, cancel)?;
        }
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        Ok(decoded)
    }
}

// Checks that code decoded in `requested` can be added to `program`.
fn admit(program: &Program, requested: &Range<u64>) -> Result<()> {
    if program
        .analysis_exclusions
        .iter()
        .any(|range| range.start < requested.end && requested.start < range.end)
    {
        return Err(Error::Refused(Refusal::DisassemblyInChangedMapping));
    }
    if !program.contains_range(requested) {
        return Err(Error::Refused(Refusal::RangeUnmapped {
            range: requested.clone(),
        }));
    }
    if splits_instruction(program, requested.start) || splits_instruction(program, requested.end) {
        return Err(Error::Refused(Refusal::SplitsInstruction));
    }
    Ok(())
}

// Checks that code decoded for `requested` contains instructions and ends on an instruction
// boundary of `program`.
fn finish(program: &Program, requested: &Range<u64>, decoded: Decoded) -> Result<Decoded> {
    if decoded.instructions.is_empty() {
        return Err(Error::Refused(Refusal::NoInstructionsIn {
            range: requested.clone(),
        }));
    }
    if splits_instruction(program, decoded.replaced.end) {
        return Err(Error::Refused(Refusal::DecodingSplitsInstruction));
    }
    Ok(decoded)
}

// Returns `true` if an instruction of `program` contains `boundary` but does not start there.
fn splits_instruction(program: &Program, boundary: u64) -> bool {
    let index = program
        .instructions
        .partition_point(|instruction| instruction.address < boundary);
    program.instructions[..index]
        .last()
        .is_some_and(|instruction| {
            boundary
                < instruction
                    .address
                    .saturating_add(instruction.bytes.len() as u64)
        })
}

// Checks that the source of `program` is unchanged. Returns `Error::Cancelled` if decoding was
// cancelled first.
fn verify(input: &Path, program: &Program, cancel: &Cancellation) -> Result<()> {
    if cancel.is_cancelled() {
        return Err(Error::Cancelled);
    }
    crate::source::verify(input, program.source_identity(), cancel)
}

impl Engine {
    // Splits `range` into windows with `walked::windows` and lifts each window on the decode server
    // for its ISA mode. Returns the lifted instructions in address order, followed by engine notes.
    fn lift_walked(
        &self,
        program: &Program,
        engine: &kirin_engine_protocol::Input,
        range: Range<u64>,
        code: &crate::references::WalkedCode,
        cancel: &Cancellation,
        verified: bool,
    ) -> Result<Lifted> {
        let mut by_isa: BTreeMap<Option<String>, Vec<Range<u64>>> = BTreeMap::new();
        for window in walked::windows(program, range, code) {
            by_isa
                .entry(isa::at(program, window.start))
                .or_default()
                .push(window);
        }
        let mut lifted = Lifted::default();
        for (isa, windows) in by_isa {
            let decoder = self.decoder(program, engine, isa.as_deref());
            let batch = self.windows(&decoder, program, &windows, cancel, verified)?;
            lifted.linear.extend(batch.linear);
            lifted.notes.extend(batch.notes);
        }
        lifted
            .linear
            .sort_by_key(|(instruction, _)| instruction.address);
        Ok(lifted)
    }
}

//
// MARK: Applying
//

/// Lifted instructions and their flows in address order.
type Linear = Vec<(kirin_core::program::Instruction, flow::Flow)>;

/// Lifted instructions and diagnostic notes from one decode batch.
#[derive(Default)]
pub(super) struct Lifted {
    pub(super) linear: Linear,
    pub(super) notes: Vec<Note>,
}

/// Code decoded from a range of a program, ready to be applied to that program.
pub struct Decoded {
    /// Range whose instructions are replaced by the decoded code.
    replaced: Range<u64>,

    /// Decoded instructions in address order.
    instructions: Vec<kirin_core::program::Instruction>,

    /// Flow of each decoded instruction keyed by address.
    flows: BTreeMap<u64, flow::Flow>,

    /// Start and end of each function whose end was found from its flow.
    extents: Vec<(u64, u64)>,

    /// Notes that the engine recorded while decoding.
    notes: Vec<Note>,
}

/// Adds the code of `decoded` to `program` in a single pass over its instructions.
///
/// All entries in `decoded` must have been decoded from `program`. Returns the notes of the
/// decoded code.
///
/// # Errors
///
/// - `Error::Protocol` if two decoded ranges overlap.
/// - `Error::Io` with `ErrorKind::OutOfMemory` if the instructions do not fit in memory.
///
/// `program` is unchanged after an error.
pub(crate) fn apply(program: &mut Program, mut decoded: Vec<Decoded>) -> Result<Vec<Note>> {
    decoded.sort_by_key(|d| d.replaced.start);
    if decoded
        .windows(2)
        .any(|pair| pair[0].replaced.end > pair[1].replaced.start)
    {
        return Err(Error::Protocol("Decoded ranges overlap".into()));
    }
    let mut flows = BTreeMap::new();
    let mut extents = BTreeMap::new();
    let mut notes = Vec::new();
    let mut replaced = Vec::with_capacity(decoded.len());
    let mut replacements = Vec::with_capacity(decoded.len());
    for code in decoded {
        flows.extend(code.flows);
        extents.extend(code.extents);
        notes.extend(code.notes);
        replaced.push(code.replaced.clone());
        replacements.push((code.replaced, code.instructions));
    }
    program
        .instructions
        .replace_ranges(replacements)
        .map_err(|error| {
            Error::Io(std::io::Error::new(
                std::io::ErrorKind::OutOfMemory,
                format!("Not enough memory to extend the instruction inventory: {error}"),
            ))
        })?;

    // A raw image has no object extents that are more reliable than the flow. In an object, the
    // flow can end a function before its trailing alignment padding, and that padding is then
    // outside every function. The blocks of a function are rebuilt only when every instruction in
    // it has a flow. Otherwise its blocks are cleared.
    let touched = |start: u64, end: u64| {
        let index = replaced.partition_point(|range| range.end <= start);
        replaced.get(index).is_some_and(|range| range.start < end)
    };
    for function in program.functions.iter_mut() {
        if let Some(end) = extents.get(&function.start) {
            function.end = *end;
        }
    }
    let blocks: Vec<_> = program
        .functions
        .iter()
        .enumerate()
        .filter(|(_, function)| touched(function.start, function.end))
        .map(|(index, function)| {
            let first = program
                .instructions
                .partition_point(|i| i.address < function.start);
            let last = program
                .instructions
                .partition_point(|i| i.address < function.end);
            let complete = program.instructions[first..last]
                .iter()
                .all(|i| flows.contains_key(&i.address));
            let blocks = if complete {
                flow::blocks(program, function, &flows)
            } else {
                Vec::new()
            };
            (index, blocks)
        })
        .collect();
    for (index, blocks) in blocks {
        program.functions[index].blocks = blocks;
    }
    program.revision = program
        .revision
        .checked_add(1)
        .ok_or_else(|| Error::Protocol("Analysis revision overflow".into()))?;
    Ok(notes)
}

/// Returns the instructions of a linear pass that can be reached from `start`, merged into ranges.
fn reachable(
    linear: &[(kirin_core::program::Instruction, flow::Flow)],
    start: u64,
) -> Vec<Range<u64>> {
    use flow::Flow;
    let at: BTreeMap<u64, usize> = linear
        .iter()
        .enumerate()
        .map(|(index, (instruction, _))| (instruction.address, index))
        .collect();
    let mut seen = BTreeSet::new();
    let mut work = vec![start];

    while let Some(address) = work.pop() {
        let Some(&index) = at.get(&address) else {
            continue;
        };
        if !seen.insert(index) {
            continue;
        }
        let (instruction, flow) = &linear[index];
        let next = address + instruction.bytes.len() as u64;

        match *flow {
            Flow::Next | Flow::Call(_) | Flow::ConditionalReturn => work.push(next),
            Flow::Jump(target) => work.push(target),
            Flow::Conditional(target) => work.extend([target, next]),
            Flow::Table(ref table) => work.extend(table.targets.iter().copied()),
            Flow::Stop | Flow::Indirect => {}
        }
    }
    let mut ranges: Vec<Range<u64>> = Vec::new();

    for index in seen {
        let instruction = &linear[index].0;
        let range = instruction.address..instruction.address + instruction.bytes.len() as u64;

        match ranges.last_mut() {
            Some(last) if last.end == range.start => last.end = range.end,
            _ => ranges.push(range),
        }
    }
    ranges
}

/// Size in bytes of the largest function that automatic decoding reads as one job.
pub const LARGEST_FUNCTION: u64 = 1 << 20;

/// Strategy for decoding a range.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Decoding<'a> {
    /// Linear decoding of ranges that the user chose to disassemble.
    Linear,

    /// Walked decoding that retains only the code decoded by the engine's reference walk.
    Walked(&'a crate::references::WalkedCode),
}

/// Returns the user seeds that lie outside the extent of every function.
///
/// Code decoded from such a seed is not part of any function. A seed inside a function extent is
/// decoded as part of that function instead.
pub fn free_seeds(program: &Program) -> Vec<u64> {
    program
        .seeds
        .keys()
        .copied()
        .filter(|seed| program.function_at(*seed).is_none())
        .collect()
}

/// Largest alignment gap read after walked code in a raw-image job.
///
/// The gap is padding only if filler fills it up to the next function. The limit assumes that code
/// is aligned to at most a 64-byte cache line. A longer gap may contain data or code that the walk
/// never reached.
const ALIGNMENT_GAP: u64 = 64;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ranges_cannot_destroy_defined_data_or_split_existing_instructions() {
        let engine = Engine::new("/nonexistent-kirin-range-test");

        for range in [0x2000..0x2004, 0x1002..0x1004, 0x1001..0x1003] {
            let mut program = kirin_core::program::sample();
            let error = engine
                .decode_ranges(
                    Path::new("unused"),
                    &mut program,
                    &[range],
                    &Cancellation::default(),
                )
                .unwrap_err();
            assert!(
                matches!(
                    error,
                    Error::Refused(Refusal::OverlapsData | Refusal::SplitsInstruction)
                ),
                "{error}"
            );
        }
    }
}
