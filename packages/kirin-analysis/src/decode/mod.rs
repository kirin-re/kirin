//! Decodes instructions incrementally through Kuna, following control flow and crawling gaps.
//!
//! - `window`: reads a range from the engine as windows.
//! - `convert`, `computed` and `constprop`: turn engine output into instructions.
//! - `filler`: recognizes padding instructions from their p-code.
//! - `descend` and `flow`: follow control flow and build blocks.
//! - `session`: the API that background jobs use.
//! - `isa`: what differs between instruction sets.

pub mod isa;

pub(crate) mod constprop;
pub(crate) mod flow;

mod computed;
mod convert;
mod descend;
mod filler;
mod session;
mod window;

pub use session::DecodeSession;

pub(crate) use computed::resolve_computed;
pub(crate) use convert::{add_formed, convert, memory_reader};
pub(crate) use window::decode_listing;

use crate::{Cancellation, Error, Kuna, Result};
use convert::convert_instructions;
use descend::{descend, reachable};
use kirin_core::program::Program;
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
    path::Path,
    time::Duration,
};
use window::lifts_past;

// Reserves room for `additional` instructions without geometric growth.
//
// A batch starts from a tightly sized snapshot, so geometric growth on its first insertion
// would allocate twice the entire instruction inventory.
fn reserve_instructions(
    instructions: &mut kirin_core::program::Instructions,
    additional: usize,
) -> Result<()> {
    if instructions.is_unique() && additional <= instructions.capacity() - instructions.len() {
        return Ok(());
    }

    // Leave room for nearby jobs in the batch without proportional spare memory. If even
    // that small allowance fails, reserve only what is required.
    instructions
        .try_reserve_exact(additional.saturating_add(4096))
        .or_else(|_| instructions.try_reserve_exact(additional))
        .map_err(|error| {
            Error::Io(std::io::Error::new(
                std::io::ErrorKind::OutOfMemory,
                format!("Not enough memory to extend the instruction inventory: {error}"),
            ))
        })
}

impl Kuna {
    /// Decodes the function starting at `address` by following its control flow.
    ///
    /// Returns an updated copy of `program` and notes for the user.
    ///
    /// # Errors
    ///
    /// Returns `Error::Protocol` if no function starts at `address`.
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
        let mut updated = program.clone();
        let notes = self
            .decode_range_mut(
                input,
                &mut updated,
                function.start..function.end,
                cancel,
                false,
                Decoding::Functions,
            )?
            .notes;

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
        self.version(cancel)?;
        crate::source::verify(input, program.source_identity(), cancel)?;
        let engine = crate::kuna::input::decode_input(input, program, cancel)?;
        let mut notes = Vec::new();
        let isa = crate::decode::isa::at(program, start);
        let linear = self.linear(
            &engine,
            program,
            (start..end, isa.as_deref()),
            cancel,
            true,
            &mut notes,
        )?;
        let ranges = reachable(&linear, start);

        if ranges.is_empty() {
            return Err(Error::Engine(format!(
                "No instruction decodes at 0x{start:x}"
            )));
        }

        Ok(ranges)
    }

    /// Decodes a bounded address range linearly, without inferring function boundaries.
    ///
    /// Returns an updated copy of `program` and notes for the user.
    pub fn decode_range(
        &self,
        input: &Path,
        program: &Program,
        requested: Range<u64>,
        cancel: &Cancellation,
    ) -> Result<(Program, Vec<String>)> {
        let mut updated = program.clone();
        let notes = self
            .decode_range_mut(
                input,
                &mut updated,
                requested,
                cancel,
                false,
                Decoding::Linear,
            )?
            .notes;

        Ok((updated, notes))
    }

    /// Decodes `requested` into `program` in place, using the strategy in `mode`.
    ///
    /// If `verified` is true, the caller has already checked the engine version and the
    /// source hash, and the final listing check is skipped.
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
        // Automatic decoding follows control flow from function starts or seeds. Explicit
        // user ranges are decoded linearly.
        mode: Decoding,
    ) -> Result<Decoded> {
        let follow_flow = mode != Decoding::Linear;
        let mut crawl_stop = None;
        if program
            .analysis_exclusions
            .iter()
            .any(|range| range.start < requested.end && requested.start < range.end)
        {
            return Err(Error::Unsupported("Disassembly of changed memory mappings is unavailable; restore the loader layout first".into()));
        }

        if !program.contains_range(&requested) {
            return Err(Error::Protocol(
                "Disassembly range must be nonempty and contained in contiguous mapped memory"
                    .into(),
            ));
        }

        // Data items and instructions are kept sorted and disjoint, so only the last item
        // starting before a boundary can reach over it.
        let before = |end: u64| program.data.partition_point(|data| data.address < end);
        if program.data[..before(requested.end)]
            .last()
            .is_some_and(|data| {
                data.address.saturating_add(data.bytes.len() as u64) > requested.start
            })
        {
            return Err(Error::Protocol(
                "Disassembly overlaps defined data; undefine the data first".into(),
            ));
        }
        let splits_instruction = |program: &Program, boundary| {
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
        };

        if splits_instruction(program, requested.start)
            || splits_instruction(program, requested.end)
        {
            return Err(Error::Protocol(
                "Disassembly range splits an existing instruction; undefine it first".into(),
            ));
        }
        let verify = || -> Result<()> {
            if cancel.is_cancelled() {
                return Err(Error::Cancelled);
            }
            crate::source::verify(input, program.source_identity(), cancel)
        };

        if !verified {
            self.version(cancel)?;
            verify()?;
        }
        let engine = crate::kuna::input::decode_input(input, program, cancel)?;
        let mut notes = Vec::new();
        let pass_isa = crate::decode::isa::at(program, requested.start);

        // The extents of a raw image may run over its data, so the first window is bounded.
        // Flow and the gap crawl resume past this window where they need to.
        let window = if follow_flow && program.raw_image.is_some() {
            requested.start..requested.end.min(requested.start.saturating_add(16 * 1024))
        } else {
            requested.clone()
        };
        let (linear, first) = self.linear_window(
            &engine,
            program,
            (window.clone(), pass_isa.as_deref()),
            cancel,
            verified,
            &mut notes,
            follow_flow && lifts_past(program),
        )?;
        let (decoded, flows, extents, replaced, data, noreturn, absorbed, crawled) = if follow_flow
        {
            let mut calls = 0;
            let started = std::time::Instant::now();
            let seed = mode == Decoding::Seed;

            // If the first pass of the job stopped short at bytes that do not decode, such
            // as a marker among the code, the resume reads the rest of the job in a single
            // run. An engine run costs about the same for 4 KiB as for 64 KiB. 32-bit ARM is
            // excluded, because a longer run can carry a mode switch into later bytes.
            let linear_end = linear
                .last()
                .map_or(window.start, |(i, _)| i.address + i.bytes.len() as u64);
            let reach = descend(program, requested.clone(), &linear, seed, |address, isa| {
                calls += 1;
                if calls > MAX_RESUMES || started.elapsed() > RESUME_TIME {
                    return Ok(None);
                }
                let mut ignored = Vec::new();
                let length = if address >= linear_end && linear_end < window.end && !program.arm32()
                {
                    64 * 1024
                } else {
                    RESUME_WINDOW
                };

                // Flow that crosses the end of this window triggers another pass.
                let range = address..requested.end.min(address.saturating_add(length));

                // Most often the first window of the job already lifted this range.
                if isa == pass_isa.as_deref()
                    && let Some(listing) = first.serve(&range)
                {
                    let decoded = convert_instructions(listing, program, range)?;
                    return self
                        .unbundle(&engine, program, isa, decoded, cancel)
                        .map(Some);
                }
                self.linear(
                    &engine,
                    program,
                    (range, isa),
                    cancel,
                    verified,
                    &mut ignored,
                )
                .map(Some)
            })?;
            notes.extend(reach.notes);
            crawl_stop = reach.crawl_stop;
            (
                reach.instructions,
                reach.flows,
                reach.extents,
                requested.start..reach.end,
                reach.data,
                reach.noreturn,
                reach.absorbed,
                reach.crawled,
            )
        } else {
            let flows = linear.iter().map(|(i, f)| (i.address, f.clone())).collect();
            let decoded: Vec<_> = linear.into_iter().map(|(i, _)| i).collect();
            let span = decoded.first().map_or(requested.start, |i| i.address)
                ..decoded
                    .last()
                    .map_or(requested.start, |i| i.address + i.bytes.len() as u64);
            (
                decoded,
                flows,
                vec![],
                span,
                BTreeMap::new(),
                BTreeSet::new(),
                BTreeSet::new(),
                BTreeMap::new(),
            )
        };

        if !verified {
            verify()?;
        }

        if decoded.is_empty() {
            return Err(Error::Engine(format!(
                "No instructions decoded for 0x{:x}-0x{:x}",
                requested.start, requested.end
            )));
        }

        if splits_instruction(program, replaced.end) {
            return Err(Error::Protocol(
                "Partial decoding would split an existing instruction; original analysis was retained"
                    .into(),
            ));
        }
        let updated = program;
        let first = updated
            .instructions
            .partition_point(|i| i.address < replaced.start);
        let last = updated
            .instructions
            .partition_point(|i| i.address < replaced.end);
        reserve_instructions(
            &mut updated.instructions,
            decoded.len().saturating_sub(last - first),
        )?;
        updated.instructions.splice(first..last, decoded);

        // Unrelated functions stay intact. Affected control-flow graphs are rebuilt when
        // every instruction of the function has a flow, and cleared otherwise.
        let mut functions = std::mem::take(&mut updated.functions);
        if updated.raw_image.is_some() {
            functions.retain(|f| !absorbed.contains(&f.start));

            // Add the functions the gap crawl found, in the mode they decoded in. The code of
            // a seed itself belongs to no function.
            for (start, end) in &extents {
                if mode == Decoding::Seed && *start == requested.start {
                    continue;
                }
                if !functions.iter().any(|f| f.start == *start) {
                    let isa = crawled.get(start).cloned().flatten().or_else(|| {
                        functions
                            .iter()
                            .find(|f| f.start < *start && *start < f.end)
                            .and_then(|f| f.isa.clone())
                    });
                    functions.push(kirin_core::program::Function {
                        name: format!("sub_{start:x}"),
                        start: *start,
                        end: *end,
                        blocks: vec![],
                        isa,
                        noreturn: false,
                        name_source: Default::default(),
                    });
                }
            }
            functions.sort_by_key(|f| f.start);
        }

        // A raw image has no object extents to trust over the flow. In an object, the flow
        // moves the end before trailing alignment padding, which then belongs to no function.
        let flow_ends: BTreeMap<u64, u64> = extents.iter().copied().collect();
        for function in functions.iter_mut() {
            if let Some(end) = flow_ends.get(&function.start) {
                function.end = *end;
            }
        }

        for function in &mut functions {
            if noreturn.contains(&function.start) {
                function.noreturn = true;
            }
            if function.start >= replaced.end || function.end <= replaced.start {
                continue;
            }
            function.blocks.clear();

            if updated.instructions[updated
                .instructions
                .partition_point(|i| i.address < function.start)
                ..updated
                    .instructions
                    .partition_point(|i| i.address < function.end)]
                .iter()
                .all(|i| flows.contains_key(&i.address))
            {
                updated.functions.push(function.clone());
                flow::blocks(updated, &flows, &data);
                *function = updated.functions.pop().unwrap();
            }
        }
        updated.functions = functions;
        updated.revision = updated
            .revision
            .checked_add(1)
            .ok_or_else(|| Error::Protocol("Analysis revision overflow".into()))?;

        if !verified {
            updated
                .listing()
                .map_err(|error| Error::Protocol(error.into()))?;
        }

        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }

        Ok(Decoded { notes, crawl_stop })
    }
}

/// Size in bytes of the largest function that automatic decoding reads as one job.
pub const LARGEST_FUNCTION: u64 = 1 << 20;

/// Strategy for decoding a range.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Decoding {
    /// Decodes linearly, as range disassembly by the user requests.
    Linear,

    /// Follows control flow from each known function start in the range.
    Functions,

    /// Follows control flow from the start of the range, a seed outside every function.
    ///
    /// The code the seed reaches belongs to no function.
    Seed,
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

/// Results of a decode besides the updated program.
pub(crate) struct Decoded {
    pub notes: Vec<String>,

    /// Address at which the gap crawl of a raw image ran out of budget.
    ///
    /// The rest of that gap is still to be read.
    pub crawl_stop: Option<u64>,
}

// Resume budget for a single job.
//
// A job may resume decoding past bytes that a linear pass stopped at or misread. Functions
// it does not reach within the budget are left as they were for a later job. On 32-bit ARM
// every literal pool ends a run, so a large function such as `vfprintf` takes dozens of
// resumes. The call count is the usual bound. The time limit stops a job whose runs are all
// slow, such as on a busy machine with lowered priority. A job stopped by the time limit
// fails for good.

/// Most engine calls a job may spend resuming decoding.
const MAX_RESUMES: usize = 64;

/// Most time a job may spend resuming decoding.
const RESUME_TIME: Duration = Duration::from_secs(8);

/// Bytes read by a resume that does not continue the first pass of the job.
const RESUME_WINDOW: u64 = 4096;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn instruction_growth_is_bounded_and_failure_preserves_the_inventory() {
        let instruction = kirin_core::program::sample().instructions.remove(0);
        let mut instructions: kirin_core::program::Instructions = vec![instruction; 50_000].into();
        let initial = instructions.capacity();
        let snapshot = instructions.clone();
        reserve_instructions(&mut instructions, 1).unwrap();
        assert_ne!(instructions.as_ptr(), snapshot.as_ptr());
        assert_eq!(snapshot.len(), 50_000);
        assert!(instructions.capacity() > initial);
        assert!(instructions.capacity() <= initial + 4097);
        let capacity = instructions.capacity();
        reserve_instructions(&mut instructions, 2000).unwrap();
        assert_eq!(instructions.capacity(), capacity);
        let before = instructions[0].address;
        let error = reserve_instructions(&mut instructions, usize::MAX).unwrap_err();
        assert!(
            matches!(error, Error::Io(error) if error.kind() == std::io::ErrorKind::OutOfMemory)
        );
        assert_eq!(instructions.len(), 50_000);
        assert_eq!(instructions.capacity(), capacity);
        assert!(
            instructions
                .iter()
                .all(|instruction| instruction.address == before)
        );
    }

    #[test]
    fn ranges_cannot_destroy_defined_data_or_split_existing_instructions() {
        let program = kirin_core::program::sample();
        let kuna = Kuna::new("/nonexistent-kirin-range-test");

        for range in [0x2000..0x2004, 0x1002..0x1004, 0x1001..0x1003] {
            let error = kuna
                .decode_range(
                    Path::new("unused"),
                    &program,
                    range,
                    &Cancellation::default(),
                )
                .unwrap_err();
            assert!(matches!(error, Error::Protocol(_)), "{error}");
            assert!(error.to_string().contains("undefine"), "{error}");
        }
    }
}
