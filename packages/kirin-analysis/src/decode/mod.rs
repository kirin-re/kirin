//! Incremental instruction decoding, flow-following, and gap-crawling via
//! Kuna. A range is read as windows (`window`), converted to instructions
//! (`convert`, `computed`, `constprop`) and followed by control flow
//! (`descend`, `flow`); `session` is the API background jobs use, and `isa`
//! holds what differs between instruction sets.
mod computed;
pub(crate) mod constprop;
mod convert;
mod descend;
pub(crate) mod flow;
pub mod isa;
mod session;
mod window;
pub(crate) use computed::resolve_computed;
pub(crate) use convert::{add_formed, convert, memory_reader};
pub use session::DecodeSession;
pub(crate) use window::decode_listing;

use crate::{Cancellation, Error, Kuna, Result};
use convert::convert_instructions;
use descend::{descend, reachable};
use kirin_model::program::Program;
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
    path::Path,
    time::Duration,
};
use window::lifts_past;

/// A batch starts from a tightly sized snapshot. Geometric growth for its
/// first insertion would allocate twice the entire instruction inventory.
fn reserve_instructions(
    instructions: &mut kirin_model::program::Instructions,
    additional: usize,
) -> Result<()> {
    if instructions.is_unique() && additional <= instructions.capacity() - instructions.len() {
        return Ok(());
    }
    // Leave room for nearby jobs in the batch, without proportional spare memory.
    // If even that small allowance fails, try just the required extent.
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

    /// Returns the half-open code ranges reachable from `start` via fall-through
    /// and direct jumps (stopping at calls, computed jumps, data items, function
    /// starts, or 16 KiB). When `into_code` is false, it also stops at already
    /// decoded instructions. Used by "Disassemble here".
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
        let engine = crate::engine::input::decode_input(input, program, cancel)?;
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

    /// Linearly decodes a bounded address range without inferring function boundaries.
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

    pub(crate) fn decode_range_mut(
        &self,
        input: &Path,
        program: &mut Program,
        requested: Range<u64>,
        cancel: &Cancellation,
        verified: bool,
        // Automatic decoding follows control flow from function starts or seeds;
        // explicit user ranges are decoded linearly.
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
        // Data and instructions are kept sorted and apart: only the last one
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
        let engine = crate::engine::input::decode_input(input, program, cancel)?;
        let mut notes = Vec::new();
        let pass_isa = crate::decode::isa::at(program, requested.start);
        // A raw image's extents may run over its data; flow and the crawl
        // resume past this window where they need to.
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
            // Where the job's own pass stopped short, at bytes that do not
            // decode (a marker among the code), resuming past them reads the
            // rest of the job in one run, as that pass would have; an engine
            // run costs much the same for 4 or 64 KiB. Not on 32-bit ARM,
            // where a longer run can carry a mode switch into later bytes.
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
                // Decode window; flow crossing its boundary triggers another pass.
                let range = address..requested.end.min(address.saturating_add(length));
                // Most often the job's own window already lifted it.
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
        // Keep unrelated functions intact and invalidate affected CFGs unless
        // full flow semantics were returned.
        let mut functions = std::mem::take(&mut updated.functions);
        if updated.raw_image.is_some() {
            functions.retain(|f| !absorbed.contains(&f.start));
            // Functions the gap crawl found, in the mode they decoded in. A
            // seed's own code belongs to no function.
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
                    functions.push(kirin_model::program::Function {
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
            // Raw discovery has no object extents to trust over the flow.
            for (start, end) in &extents {
                if let Some(function) = functions.iter_mut().find(|f| f.start == *start) {
                    function.end = *end;
                }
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

/// The largest function automatic decoding reads as one job.
pub const LARGEST_FUNCTION: u64 = 1 << 20;

/// How a range is decoded.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Decoding {
    /// Linearly, as a user's range disassembly asks.
    Linear,
    /// By control flow from each known function start in it.
    Functions,
    /// By control flow from its start, a seed outside every function: the
    /// code it reaches belongs to no function.
    Seed,
}

/// The user's seeds outside every function's extent. Code decoded from one
/// belongs to no function; a seed inside an extent is decoded as part of
/// that function.
pub fn free_seeds(program: &Program) -> Vec<u64> {
    program
        .seeds
        .keys()
        .copied()
        .filter(|seed| program.function_at(*seed).is_none())
        .collect()
}

/// What a decode produced besides the updated program.
pub(crate) struct Decoded {
    pub notes: Vec<String>,
    /// Where a raw image's gap crawl ran out of budget: the rest of that gap
    /// is still to be read.
    pub crawl_stop: Option<u64>,
}

/// Engine calls and time a job may spend resuming decoding past bytes a
/// linear pass stopped at or misread. Functions it does not reach in that
/// budget are left as they were for a later job. The calls are the bound;
/// the time (16 windows of half a second, niced on a busy machine) only
/// stops runs that are all slow, since a job stopped by it fails for good.
const MAX_RESUMES: usize = 16;
const RESUME_TIME: Duration = Duration::from_secs(8);
const RESUME_WINDOW: u64 = 4096;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn instruction_growth_is_bounded_and_failure_preserves_the_inventory() {
        let instruction = kirin_model::program::sample().instructions.remove(0);
        let mut instructions: kirin_model::program::Instructions = vec![instruction; 50_000].into();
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
        let program = kirin_model::program::sample();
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
