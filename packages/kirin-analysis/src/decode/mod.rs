//! Decodes instructions incrementally through the engine, keeping the code that the engine's
//! reference walk reaches.
//!
//! - `window`: lifts a range on a decode server as windows.
//! - `pcode`: the lifted instructions those windows hold.
//! - `convert`, `computed` and `constprop`: turn lifted instructions into instructions.
//! - `filler`: recognizes padding instructions from their p-code.
//! - `walked`: keeps the code that the engine's reference walk decoded, and `flow` builds
//!   its blocks.
//! - `session`: the API that background jobs use.
//! - `isa`: what differs between instruction sets.

pub mod isa;

pub(crate) mod constprop;
pub(crate) mod flow;

mod computed;
mod convert;
mod filler;
mod pcode;
mod session;
mod walked;
mod window;

pub use session::DecodeSession;

pub(crate) use computed::resolve_computed;
pub(crate) use convert::{add_formed, convert, memory_reader};
pub(crate) use window::lift;

use crate::{Cancellation, Engine, Error, Result};
use kirin_core::program::Program;
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
    path::Path,
};

impl Engine {
    /// Decodes the function starting at `address` from the code the reference walk reaches.
    ///
    /// Walks the whole program first, so it suits small programs. Background analysis
    /// instead shares a single walk across its jobs.
    ///
    /// Returns an updated copy of `program` and notes for the user.
    ///
    /// # Errors
    ///
    /// Returns `Error::Protocol` if no function starts at `address`, and the engine's
    /// failure if the walk fails.
    pub fn decode_function(
        &self,
        input: &Path,
        program: &Program,
        address: u64,
        cancel: &Cancellation,
    ) -> Result<(Program, Vec<String>)> {
        let function = program
            .functions
            .iter()
            .find(|f| f.start == address)
            .ok_or_else(|| Error::Protocol("No function starts at the requested address".into()))?;
        crate::source::verify(input, program.source_identity(), cancel)?;
        let roots = crate::references::roots(program, &BTreeSet::new());
        let code = self.walked_code(input, program, &roots, cancel)?;
        let mut updated = program.clone();
        let notes = self.decode_range_mut(
            input,
            &mut updated,
            function.start..function.end,
            cancel,
            false,
            Decoding::Walked(&code),
        )?;
        Ok((updated, notes))
    }

    /// Returns the half-open code ranges reachable from `start` through fall-through and jumps.
    ///
    /// Only direct jumps are followed. The walk stops at calls, computed jumps, data items,
    /// function starts and after 16 KiB. If `into_code` is false, it also stops at
    /// instructions that are already decoded. The "Disassemble here" command uses this.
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
            .ok_or_else(|| Error::Protocol(format!("0x{start:x} is not mapped")))?
            .min(next_item)
            .min(start.saturating_add(16 * 1024));

        if program
            .analysis_exclusions
            .iter()
            .any(|range| range.start < end && start < range.end)
        {
            return Err(Error::Unsupported("Disassembly of changed memory mappings is unavailable; restore the loader layout first".into()));
        }
        crate::source::verify(input, program.source_identity(), cancel)?;
        let engine = crate::engine::input::decode_input(input, program, cancel)?;
        let isa = crate::decode::isa::at(program, start);
        let decoder = self.decoder(program, &engine, isa.as_deref());
        let (linear, _) = self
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
            return Err(Error::Engine(format!(
                "No instruction decodes at 0x{start:x}"
            )));
        }

        Ok(ranges)
    }

    /// Decodes each of `ranges` linearly into `program`, without inferring function
    /// boundaries.
    ///
    /// The ranges of each instruction set are lifted in a single engine request, and the
    /// program is checked once afterwards. Returns notes for the user. On an error, the
    /// caller discards `program`.
    ///
    /// # Errors
    ///
    /// Returns `Error::Protocol` if a range is unmapped, overlaps defined data or another
    /// range, or splits an existing instruction, and `Error::Unsupported` if it overlaps
    /// changed mappings.
    pub fn decode_ranges(
        &self,
        input: &Path,
        program: &mut Program,
        ranges: &[Range<u64>],
        cancel: &Cancellation,
    ) -> Result<Vec<String>> {
        if ranges.iter().any(|range| program.data_overlaps(range)) {
            return Err(Error::Protocol(
                "Disassembly overlaps defined data; undefine the data first".into(),
            ));
        }
        let decoded = self.decode_linear(input, program, ranges, cancel, false)?;
        let notes = apply(program, decoded)?;
        program
            .check()
            .map_err(|error| Error::Protocol(error.into()))?;
        Ok(notes)
    }

    /// Decodes `requested` into `program` in place, using the strategy in `mode`.
    ///
    /// If `verified` is true, the caller has already checked the source hash, decoding runs
    /// as background work, and the final program check is skipped.
    ///
    /// # Errors
    ///
    /// Returns `Error::Protocol` if the range is unmapped, overlaps defined data or splits
    /// an existing instruction, and `Error::Unsupported` if it overlaps changed mappings.
    pub(crate) fn decode_range_mut(
        &self,
        input: &Path,
        program: &mut Program,
        requested: Range<u64>,
        cancel: &Cancellation,
        verified: bool,
        mode: Decoding<'_>,
    ) -> Result<Vec<String>> {
        if program.data_overlaps(&requested) {
            return Err(Error::Protocol(
                "Disassembly overlaps defined data; undefine the data first".into(),
            ));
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

    /// Decodes `requested` from `program` without changing it, using the strategy in `mode`.
    ///
    /// [`apply`] adds the result to `program`. The caller removes data items in `requested`
    /// first. If `verified` is true, the caller has already checked the source hash.
    ///
    /// # Errors
    ///
    /// Returns `Error::Protocol` if the range is unmapped or splits an existing instruction,
    /// and `Error::Unsupported` if it overlaps changed mappings.
    pub(crate) fn decode(
        &self,
        input: &Path,
        program: &Program,
        requested: Range<u64>,
        cancel: &Cancellation,
        verified: bool,
        // Automatic decoding keeps the code the reference walk decoded. Explicit user
        // ranges are decoded linearly.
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

    // Decodes each of `ranges` linearly from `program` without changing it. The ranges of
    // each instruction set share a single engine request, because each request forks the
    // decode server.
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
            let linear = self.linear(&decoder, program, &ranges, cancel, verified)?;
            for ((linear, notes), requested) in linear.into_iter().zip(ranges) {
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

    // Decodes `requested` from `program` without changing it, keeping the code that the
    // reference walk decoded.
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

        // A raw image keeps only the code the walk decoded and the padding that follows it,
        // so its window ends at the alignment gap after that code instead of running over
        // data.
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
        let (linear, lifted) =
            self.lift_walked(program, &engine, window, code, cancel, verified)?;
        notes.extend(lifted);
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

// Checks that `program` can take code decoded in `requested`.
fn admit(program: &Program, requested: &Range<u64>) -> Result<()> {
    if program
        .analysis_exclusions
        .iter()
        .any(|range| range.start < requested.end && requested.start < range.end)
    {
        return Err(Error::Unsupported("Disassembly of changed memory mappings is unavailable; restore the loader layout first".into()));
    }
    if !program.contains_range(requested) {
        return Err(Error::Protocol(
            "Disassembly range must be nonempty and contained in contiguous mapped memory".into(),
        ));
    }
    if splits_instruction(program, requested.start) || splits_instruction(program, requested.end) {
        return Err(Error::Protocol(
            "Disassembly range splits an existing instruction; undefine it first".into(),
        ));
    }
    Ok(())
}

// Checks that code decoded for `requested` holds instructions and ends on an instruction
// boundary of `program`.
fn finish(program: &Program, requested: &Range<u64>, decoded: Decoded) -> Result<Decoded> {
    if decoded.instructions.is_empty() {
        return Err(Error::Engine(format!(
            "No instructions decoded for 0x{:x}-0x{:x}",
            requested.start, requested.end
        )));
    }
    if splits_instruction(program, decoded.replaced.end) {
        return Err(Error::Protocol(
            "Partial decoding would split an existing instruction; original analysis was retained"
                .into(),
        ));
    }
    Ok(decoded)
}

// Returns true if an instruction of `program` covers `boundary` without starting there.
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

// Checks that the source of `program` is unchanged, unless decoding was cancelled.
fn verify(input: &Path, program: &Program, cancel: &Cancellation) -> Result<()> {
    if cancel.is_cancelled() {
        return Err(Error::Cancelled);
    }
    crate::source::verify(input, program.source_identity(), cancel)
}

impl Engine {
    // Lifts the windows that `walked::windows` splits `range` into, each on the decode server
    // for the mode of its code. Returns their instructions in address order, and the notes
    // of the engine.
    fn lift_walked(
        &self,
        program: &Program,
        engine: &kirin_engine_protocol::Input,
        range: Range<u64>,
        code: &crate::references::WalkedCode,
        cancel: &Cancellation,
        verified: bool,
    ) -> Result<(Linear, Vec<String>)> {
        let mut by_isa: BTreeMap<Option<String>, Vec<Range<u64>>> = BTreeMap::new();
        for window in walked::windows(program, range, code) {
            by_isa
                .entry(isa::at(program, window.start))
                .or_default()
                .push(window);
        }
        let mut linear = Vec::new();
        let mut notes = Vec::new();
        for (isa, windows) in by_isa {
            let decoder = self.decoder(program, engine, isa.as_deref());
            linear.extend(self.windows(&decoder, program, &windows, cancel, verified, &mut notes)?);
        }
        linear.sort_by_key(|(instruction, _)| instruction.address);
        Ok((linear, notes))
    }
}

/// Instructions and their flow, in address order, as decoding lifts them.
type Linear = Vec<(kirin_core::program::Instruction, flow::Flow)>;

/// Code decoded from a range of a program, which [`apply`] adds to that program.
pub struct Decoded {
    /// Range whose instructions the decoded code replaces.
    replaced: Range<u64>,
    instructions: Vec<kirin_core::program::Instruction>,
    flows: BTreeMap<u64, flow::Flow>,

    /// Functions whose end the flow decided, with that end.
    extents: Vec<(u64, u64)>,
    notes: Vec<String>,
}

/// Adds the code of `decoded`, all decoded from `program`, in a single pass over its
/// instructions.
///
/// Returns the notes of the decoded code.
///
/// # Errors
///
/// Returns `Error::Protocol` if two decoded ranges overlap, and an `OutOfMemory` I/O error
/// if the instructions do not fit in memory. `program` is unchanged after an error.
pub(crate) fn apply(program: &mut Program, mut decoded: Vec<Decoded>) -> Result<Vec<String>> {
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

    // A raw image has no object extents to trust over the flow. In an object, the flow
    // moves the end before trailing alignment padding, which then belongs to no function.
    // Affected control-flow graphs are rebuilt when every instruction of the function has a
    // flow, and cleared otherwise.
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

/// Returns the instructions of a linear pass reachable from `start`, merged into ranges.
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
    /// Decodes linearly, as range disassembly by the user requests.
    Linear,

    /// Keeps the code that the engine's reference walk decoded in the range.
    Walked(&'a crate::references::WalkedCode),
}

/// Returns the user seeds that lie outside the extent of every function.
///
/// Code decoded from such a seed belongs to no function. A seed inside a function extent is
/// decoded as part of that function instead.
pub fn free_seeds(program: &Program) -> Vec<u64> {
    program
        .seeds
        .keys()
        .copied()
        .filter(|seed| program.function_at(*seed).is_none())
        .collect()
}

/// Largest alignment gap that a job of a raw image reads after the code the walk decoded.
///
/// The gap holds padding only when filler fills it up to the next function. Code is aligned
/// to at most a 64-byte cache line, so a longer gap holds data or code the walk never reached.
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
            assert!(matches!(error, Error::Protocol(_)), "{error}");
            assert!(error.to_string().contains("undefine"), "{error}");
        }
    }
}
