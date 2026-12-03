//! Incremental instruction decoding, flow-following, and gap-crawling via Kuna.
use crate::{Cancellation, Error, Kuna, Result, decode_listing, flow, process, wire};
use kirin_domain::program::{Instruction, MemoryReference, Program, ReferenceKind};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::{OsStr, OsString},
    io::Write,
    ops::Range,
    path::Path,
    time::Duration,
};

/// A batch starts from a tightly sized snapshot. Geometric growth for its
/// first insertion would allocate twice the entire instruction inventory.
fn reserve_instructions(
    instructions: &mut kirin_domain::program::Instructions,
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

/// Constants below this are offsets and small integers far more often than
/// addresses, even when an image maps its first page.
const MIN_CONSTANT_ADDRESS: u64 = 0x1000;

pub(crate) fn convert(
    instruction: wire::Instruction,
    architecture: &str,
    range: Range<u64>,
) -> Result<(Instruction, flow::Flow)> {
    let bytes = wire::hex_bytes(&instruction.bytes)?;
    if bytes.is_empty() || bytes.len() as u64 != instruction.size {
        return Err(Error::Protocol(
            "Instruction size disagrees with its bytes".into(),
        ));
    }
    let end = instruction
        .address
        .checked_add(instruction.size)
        .ok_or_else(|| Error::Protocol("Instruction address overflow".into()))?;
    if instruction.address < range.start || end > range.end {
        return Err(Error::Protocol(
            "Kuna returned an instruction outside the requested range".into(),
        ));
    }
    let flow = instruction.flow();
    let memory_references = instruction.memory_references(architecture);
    let (target, reference_kind) = match flow {
        flow::Flow::Call(target) => (Some(target), ReferenceKind::Call),
        flow::Flow::Jump(target) => (Some(target), ReferenceKind::Branch),
        flow::Flow::Conditional(target) => (Some(target), ReferenceKind::ConditionalBranch),
        _ => (None, ReferenceKind::Unknown),
    };
    Ok((
        Instruction {
            address: instruction.address,
            bytes: bytes.into(),
            mnemonic: instruction.mnemonic.into(),
            operands: instruction.operands.into(),
            target,
            memory_references: memory_references.into(),
            reference_kind,
        },
        flow,
    ))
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
        let engine = crate::container::decode_input(input, program, cancel)?;
        let mut notes = Vec::new();
        let isa = crate::isa::at(program, start);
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
        let engine = crate::container::decode_input(input, program, cancel)?;
        let mut notes = Vec::new();
        let pass_isa = crate::isa::at(program, requested.start);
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
                    functions.push(kirin_domain::program::Function {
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

    /// Splits each branch that p-code bundles with its delay slot into the
    /// two instructions disassembly shows (`split_bundles`).
    pub(crate) fn unbundle(
        &self,
        engine: &crate::container::Input,
        program: &Program,
        isa: Option<&str>,
        decoded: Vec<(Instruction, flow::Flow)>,
        cancel: &Cancellation,
    ) -> Result<Vec<(Instruction, flow::Flow)>> {
        if !has_delay_slots(&program.architecture) || decoded.is_empty() {
            return Ok(decoded);
        }
        let start = decoded[0].0.address;
        let last = &decoded[decoded.len() - 1].0;
        let end = last.address + last.bytes.len() as u64;
        let range = format!("0x{start:x}-0x{end:x}");
        let limit = (end - start).to_string();
        let isa = crate::isa::args(isa);
        let listing: wire::PlainListing = self.query(
            &[
                OsStr::new("disassemble"),
                engine.path.as_os_str(),
                OsStr::new(&range),
                OsStr::new("--as"),
                OsStr::new("code"),
                OsStr::new("--count"),
                OsStr::new(&limit),
                OsStr::new("--bytes"),
                OsStr::new(&limit),
                OsStr::new("--json"),
            ]
            .into_iter()
            .chain(engine.args())
            .chain(
                crate::isa::decode_mode(program)
                    .iter()
                    .map(|arg| arg.as_os_str()),
            )
            .chain(isa.iter().map(|arg| arg.as_os_str()))
            .collect::<Vec<_>>(),
            cancel,
        )?;
        Ok(split_bundles(decoded, &listing.instructions))
    }

    /// One linear decode from `range.start`, stopping where Kuna stops.
    fn linear(
        &self,
        engine: &crate::container::Input,
        program: &Program,
        window: (Range<u64>, Option<&str>),
        cancel: &Cancellation,
        verified: bool,
        notes: &mut Vec<String>,
    ) -> Result<Vec<(Instruction, flow::Flow)>> {
        self.linear_window(engine, program, window, cancel, verified, notes, false)
            .map(|(decoded, _)| decoded)
    }

    /// `linear`, and the window it read. With `past` (flow decoding), the
    /// engine also lifts past the bytes the decode stopped at
    /// (`Window::serve`).
    #[allow(clippy::too_many_arguments)]
    fn linear_window(
        &self,
        engine: &crate::container::Input,
        program: &Program,
        (requested, isa): (Range<u64>, Option<&str>),
        cancel: &Cancellation,
        verified: bool,
        notes: &mut Vec<String>,
        past: bool,
    ) -> Result<(Linear, std::sync::Arc<Window>)> {
        let range = format!("0x{:x}-0x{:x}", requested.start, requested.end);
        let mode = isa;
        let engine = &engine.window(&requested, cancel)?;
        let args = window_args(engine, program, requested.clone(), isa, past);
        let args: Vec<&OsStr> = args.iter().map(OsString::as_os_str).collect();
        let key = windows::key(&self.executable, &engine.path, &args);
        let window = windows::fetch(key, || {
            run_window(
                &self.executable,
                &args,
                cancel,
                verified,
                program,
                &requested,
            )
        })?;
        notes.extend(window.notes.iter().cloned());
        if let Some((address, message)) = &window.error {
            notes.push(format!(
                "Decoding {range} stopped at 0x{address:x}: {message}"
            ));
        }
        if window.truncated {
            notes.push(format!("Decoding {range} is incomplete"));
        }
        let decoded = window.decoded.clone().map_err(Error::Protocol)?;
        Ok((
            self.unbundle(engine, program, mode, decoded, cancel)?,
            window,
        ))
    }
}

/// Instructions and flow operations produced by a linear decode.
type Linear = Vec<(Instruction, flow::Flow)>;

/// The engine arguments of a linear decode of `range` in mode `isa`.
fn window_args(
    engine: &crate::container::Input,
    program: &Program,
    range: Range<u64>,
    isa: Option<&str>,
    past: bool,
) -> Vec<OsString> {
    let limit = (range.end - range.start).to_string();
    // `with_range` rewrites the range (third) and both limits.
    [
        OsString::from("raw-pcode"),
        engine.path.clone().into_os_string(),
        format!("0x{:x}-0x{:x}", range.start, range.end).into(),
        "--count".into(),
        limit.clone().into(),
        "--bytes".into(),
        limit.into(),
        "--json".into(),
    ]
    .into_iter()
    .chain(engine.args().map(OsStr::to_owned))
    .chain(crate::isa::decode_mode(program))
    .chain(crate::isa::args(isa))
    .chain(past.then(|| "--past-undecodable".into()))
    .collect()
}

/// Whether flow decoding of `program` lifts past bytes that do not decode
/// (`Window::serve`): not on 32-bit ARM, where a run carries context from
/// one instruction to the next (the mode, an IT block's conditions), so a
/// served resume can differ from a run of its own. Tried on the ARM raw
/// corpus image: 1 of 13 served resumes differed (Thumb, 9 instructions
/// against 84), and with the walk stepping a byte past each skipped word,
/// few resumes landed where the window held an instruction.
fn lifts_past(program: &Program) -> bool {
    !program.arm32()
}

/// A decoding window as analysis reads it: the engine's listing converted
/// to instructions and their flow. Conversion reads only the program's
/// fixed facts (architecture, layout, regions, mapped bytes), so it runs
/// wherever the window is fetched, ahead of the job that reads it.
#[derive(Clone)]
pub(crate) struct Window {
    notes: Vec<String>,
    /// Where and why the engine stopped early.
    error: Option<(u64, String)>,
    truncated: bool,
    /// The instructions, or why the listing could not be read.
    decoded: std::result::Result<Vec<(Instruction, flow::Flow)>, String>,
    /// With `--past-undecodable`: what the engine lifted after the first
    /// unit that did not lift, as it printed it, and the units that did not
    /// lift. `decoded` ends where a plain run would have stopped.
    beyond: Vec<wire::Instruction>,
    skipped: BTreeSet<u64>,
}
impl Window {
    /// The listing a plain linear run over `range` would print, when this
    /// window's engine output holds it: the instructions from `range.start`,
    /// one after another, up to a unit that does not lift, an instruction
    /// that would cross `range.end`, or `range.end`. A run from elsewhere
    /// lifts each instruction exactly as one starting there (checked), so
    /// flow resuming past where the window's decode stopped (MSVC's jump
    /// tables in `.text`, a marker word) needs no engine run of its own.
    /// `None` when it does not hold it: `range.start` not where an
    /// instruction or skipped unit begins, or the listing ending first.
    fn serve(&self, range: &Range<u64>) -> Option<Vec<wire::Instruction>> {
        if self.skipped.contains(&range.start) {
            return Some(Vec::new());
        }
        let first = self.beyond.partition_point(|i| i.address < range.start);
        if self.beyond.get(first)?.address != range.start {
            return None;
        }
        let mut cursor = range.start;
        let mut listing = Vec::new();
        for instruction in &self.beyond[first..] {
            if instruction.address != cursor {
                break;
            }
            let end = cursor.checked_add(instruction.size)?;
            if end > range.end {
                return Some(listing);
            }
            listing.push(instruction.clone());
            cursor = end;
            if cursor == range.end {
                return Some(listing);
            }
        }
        self.skipped.contains(&cursor).then_some(listing)
    }

    /// The window as a plain run, without what it lifted past where that
    /// run would have stopped: `None` when it lifted nothing past it.
    fn plain(&self) -> Option<Window> {
        if self.beyond.is_empty() && self.skipped.is_empty() {
            return None;
        }
        Some(Window {
            notes: self.notes.clone(),
            error: self.error.clone(),
            truncated: self.truncated,
            decoded: self.decoded.clone(),
            beyond: Vec::new(),
            skipped: BTreeSet::new(),
        })
    }

    /// About how much memory the window holds.
    fn size(&self) -> usize {
        let beyond: usize = self
            .beyond
            .iter()
            .map(|instruction| {
                std::mem::size_of::<wire::Instruction>()
                    + instruction.bytes.len()
                    + instruction.mnemonic.len()
                    + instruction.operands.len()
                    + instruction
                        .ops
                        .iter()
                        .map(|op| {
                            std::mem::size_of::<wire::Op>()
                                + op.inputs.len() * std::mem::size_of::<wire::Varnode>()
                        })
                        .sum::<usize>()
            })
            .sum();
        beyond
            + self.decoded.as_ref().map_or(0, |decoded| {
                decoded
                    .iter()
                    .map(|(instruction, _)| {
                        std::mem::size_of::<(Instruction, flow::Flow)>()
                            + instruction.bytes.len()
                            + instruction.mnemonic.len()
                            + instruction.operands.len()
                            + instruction.memory_references.len()
                                * std::mem::size_of::<MemoryReference>()
                    })
                    .sum()
            })
    }
}

/// Runs a decoding window and converts it for `program` (or its facts):
/// background work (bounded to two seconds) once the session verified its
/// input, else foreground. Returns the window and its size in memory.
fn run_window(
    executable: &Path,
    args: &[&OsStr],
    cancel: &Cancellation,
    verified: bool,
    program: &Program,
    requested: &Range<u64>,
) -> Result<(std::sync::Arc<Window>, usize)> {
    let listing = run_listing(executable, args, cancel, verified, requested.clone())?;
    let window = convert_window(listing, program, requested.clone());
    let size = window.size();
    Ok((std::sync::Arc::new(window), size))
}

/// The output of one linear decode run. Dense code can print more than
/// the runner keeps (a 64 KiB window of QEMU's x86-64 code prints over
/// 64 MB of p-code), so a run that overflows is read again in halves,
/// the second from where the first stopped at its end: the same listing,
/// in two runs.
fn run_listing(
    executable: &Path,
    args: &[&OsStr],
    cancel: &Cancellation,
    verified: bool,
    range: Range<u64>,
) -> Result<wire::Disassembly> {
    if range.end - range.start > PIECE {
        let piece = range.start + PIECE;
        return split_listing(executable, args, cancel, verified, range, piece);
    }
    let run =
        |timeout| process::run_output_with_priority(executable, args, cancel, timeout, verified);
    let result = match run(if verified {
        BACKGROUND_TIME
    } else {
        FOREGROUND_TIME
    }) {
        // A background engine runs niced beside others and the user's
        // decompiles, so a window that takes half a second alone can pass
        // its limit on a busy machine. Running out of time says nothing
        // about the bytes: the window runs again with the foreground limit,
        // so what decodes never depends on timing.
        Err(Error::Engine(message)) if verified && message == process::TIMED_OUT => {
            run(FOREGROUND_TIME)
        }
        result => result,
    };
    let output = match result {
        Err(Error::Engine(message))
            if message == process::OUTPUT_OVERFLOW && range.end - range.start >= 2 * MIN_SPLIT =>
        {
            let middle = range.start + (range.end - range.start) / 2;
            return split_listing(executable, args, cancel, verified, range, middle);
        }
        output => output?,
    };
    decode_listing(output)
}

/// How long a background decoding window may run at first, so a stuck one
/// does not hold a job, and how long any window may run.
const BACKGROUND_TIME: Duration = Duration::from_secs(2);
const FOREGROUND_TIME: Duration = Duration::from_secs(120);

/// The largest function automatic decoding reads as one job.
pub const LARGEST_FUNCTION: u64 = 1 << 20;

/// Halves no shorter than this; a shorter run that overflows fails.
const MIN_SPLIT: u64 = 1024;

/// A longer window is read as consecutive runs of this many bytes: one run
/// would print more than the output limit (x86-64 prints ~48 MB per
/// 64 KiB) and be read again in halves, each overflowing in turn.
const PIECE: u64 = 64 * 1024;

/// `range` read as a run up to `middle` and one from where that stopped:
/// the same listing as one run, which a decode stops at the first byte it
/// cannot read either way.
fn split_listing(
    executable: &Path,
    args: &[&OsStr],
    cancel: &Cancellation,
    verified: bool,
    range: Range<u64>,
    middle: u64,
) -> Result<wire::Disassembly> {
    let run = |range: Range<u64>| {
        let args = with_range(args, &range);
        let args: Vec<&OsStr> = args.iter().map(OsString::as_os_str).collect();
        run_listing(executable, &args, cancel, verified, range)
    };
    let mut first = run(range.start..middle)?;
    // A run past undecodable units that skipped one goes no further: a
    // plain run stopped there, and what the first part lifted past it
    // answers the resumes nearby. Reading every further piece of a long
    // extent of data cost one engine run after another.
    if !first.skipped.is_empty() {
        return Ok(first);
    }
    let end = first
        .instructions
        .last()
        .map_or(range.start, |i| i.address + i.size);
    // The first half stops at its end, before an instruction that crosses
    // it, or where the whole run would have stopped too.
    let resume = match &first.error {
        Some(error) if error.address == end && error.message.contains("crosses the requested") => {
            Some(error.address)
        }
        None if end >= middle => Some(end),
        _ => None,
    };
    let Some(resume) = resume.filter(|resume| *resume < range.end) else {
        return Ok(first);
    };
    let second = run(resume..range.end)?;
    first.instructions.extend(second.instructions);
    first.skipped = second.skipped;
    first.notes.extend(second.notes);
    first.error = second.error;
    first.stop_reason = second.stop_reason;
    first.truncated = second.truncated;
    Ok(first)
}

/// `args` of a linear decode (`window_args`) for `range` instead.
fn with_range(args: &[&OsStr], range: &Range<u64>) -> Vec<OsString> {
    let length = (range.end - range.start).to_string();
    let mut out: Vec<OsString> = args.iter().map(|arg| arg.to_os_string()).collect();
    out[2] = format!("0x{:x}-0x{:x}", range.start, range.end).into();
    for (index, arg) in args.iter().enumerate() {
        if (*arg == "--count" || *arg == "--bytes") && index + 1 < out.len() {
            out[index + 1] = length.clone().into();
        }
    }
    out
}

/// The instructions of one linear decode from `requested.start`, as far as
/// the engine went.
fn convert_window(
    mut listing: wire::Disassembly,
    program: &Program,
    requested: Range<u64>,
) -> Window {
    // A run past undecodable units reads as the plain run up to the first
    // of them (stopped there, truncated), plus what lies beyond it.
    let beyond = match listing.skipped.first() {
        Some(first) => {
            let at = listing
                .instructions
                .partition_point(|i| i.address < first.address);
            listing.error = Some(first.clone());
            listing.truncated = true;
            listing.instructions.split_off(at)
        }
        None => Vec::new(),
    };
    let mut window = Window {
        notes: listing.notes,
        error: listing.error.map(|error| (error.address, error.message)),
        truncated: listing.truncated,
        decoded: Ok(Vec::new()),
        beyond,
        skipped: listing.skipped.iter().map(|s| s.address).collect(),
    };
    window.decoded = convert_instructions(listing.instructions, program, requested).map_err(
        |error| match error {
            Error::Protocol(message) => message,
            other => other.to_string(),
        },
    );
    window
}

fn convert_instructions(
    instructions: Vec<wire::Instruction>,
    program: &Program,
    requested: Range<u64>,
) -> Result<Vec<(Instruction, flow::Flow)>> {
    let mut decoded = Vec::with_capacity(instructions.len());
    let mut cursor = requested.start;
    // Absolute code: a raw image, or an object Kirin laid out.
    let raw = program.raw_image.is_some() || program.relocatable;
    let mut propagator = crate::constprop::Propagator::new(program.layout.big_endian);
    let memory = memory_reader(program);
    for instruction in instructions {
        let resolved = propagator.step(&instruction, &memory);
        let formed = propagator.formed().to_vec();
        let (indexed, constants) = if raw {
            (
                instruction.indexed_accesses(),
                instruction.constant_addresses(),
            )
        } else {
            (vec![], vec![])
        };
        let (mut instruction, mut flow) =
            convert(instruction, &program.architecture, requested.clone())?;
        resolve_computed(program, &mut instruction, &mut flow, resolved);
        add_formed(program, &mut instruction, &formed);
        // Without object metadata or position-independent code (or with
        // an object's relocations applied), an immediate inside the
        // mapped image is how code names its data;
        // an indexed access at one gives the table's element width.
        let mapped = |address: u64| {
            address >= MIN_CONSTANT_ADDRESS
                && address
                    .checked_add(1)
                    .is_some_and(|end| program.contains_range(&(address..end)))
        };
        let references = &mut instruction.memory_references;
        for (address, write, size) in indexed {
            let kind = if write {
                ReferenceKind::Write
            } else {
                ReferenceKind::Read
            };
            if mapped(address)
                && !references
                    .iter()
                    .any(|r| r.address == address && r.kind == kind)
            {
                references.push(MemoryReference {
                    address,
                    kind,
                    size: u8::try_from(size).unwrap_or(0),
                });
            }
        }
        for address in constants {
            if mapped(address) && !references.iter().any(|r| r.address == address) {
                references.push(MemoryReference {
                    address,
                    kind: ReferenceKind::Address,
                    size: 0,
                });
            }
        }
        if instruction.address != cursor {
            return Err(Error::Protocol(
                "Kuna returned noncontiguous instructions for linear decoding".into(),
            ));
        }
        cursor += instruction.bytes.len() as u64;
        if instruction.bytes.iter().enumerate().any(|(offset, byte)| {
            program.byte_at(instruction.address + offset as u64) != Some(*byte)
        }) {
            return Err(Error::Protocol(
                "Decoded bytes disagree with the loaded image".into(),
            ));
        }
        decoded.push((instruction, flow));
    }
    Ok(decoded)
}

/// Adds the addresses `instruction` formed from propagated values
/// (`constprop::Formed`) that lie in mapped memory as its references.
pub(crate) fn add_formed(
    program: &Program,
    instruction: &mut Instruction,
    formed: &[crate::constprop::Formed],
) {
    use crate::constprop::Formed;
    for &formed in formed {
        let (address, kind, size) = match formed {
            Formed::Read(address, size) => (address, ReferenceKind::Read, size),
            Formed::Write(address, size) => (address, ReferenceKind::Write, size),
            Formed::Address(address) => (address, ReferenceKind::Address, 0),
        };
        let mapped = address >= MIN_CONSTANT_ADDRESS
            && address
                .checked_add(size.max(1))
                .is_some_and(|end| program.contains_range(&(address..end)));
        let references = &mut instruction.memory_references;
        if mapped
            && !references
                .iter()
                .any(|r| r.address == address && r.kind == kind)
        {
            references.push(MemoryReference {
                address,
                kind,
                size: u8::try_from(size).unwrap_or(0),
            });
        }
    }
}

/// Instruction sets whose branches have delay slots: p-code lifts the
/// branch with its slot as one instruction.
pub(crate) fn has_delay_slots(architecture: &str) -> bool {
    let architecture = architecture.to_ascii_lowercase();
    ["mips", "sparc", "pa-risc", "superh"]
        .iter()
        .any(|prefix| architecture.starts_with(prefix))
}

/// Splits bundles in `decoded` where `plain` (disassembly of the same
/// bytes) shows two instructions: the branch, then its delay slot. The
/// transfer happens after the slot, so the slot takes the bundle's flow
/// and the branch flows into it; the branch keeps its target, text and
/// references.
pub(crate) fn split_bundles(
    decoded: Vec<(Instruction, flow::Flow)>,
    plain: &[wire::PlainInstruction],
) -> Vec<(Instruction, flow::Flow)> {
    let at: std::collections::HashMap<u64, &wire::PlainInstruction> =
        plain.iter().map(|i| (i.address, i)).collect();
    let mut out = Vec::with_capacity(decoded.len());
    for (mut instruction, flow) in decoded {
        let size = instruction.bytes.len() as u64;
        let first = at.get(&instruction.address).map(|i| i.size);
        let slot = first.and_then(|first| at.get(&(instruction.address + first)));
        match (first, slot) {
            (Some(first), Some(slot)) if first < size && first + slot.size == size => {
                let bytes = instruction.bytes.split_off(first as usize);
                let slot = Instruction {
                    address: instruction.address + first,
                    bytes,
                    mnemonic: slot.mnemonic.as_str().into(),
                    operands: slot.operands.as_str().into(),
                    target: None,
                    reference_kind: ReferenceKind::Unknown,
                    memory_references: Default::default(),
                };
                out.push((instruction, flow::Flow::Next));
                out.push((slot, flow));
            }
            _ => out.push((instruction, flow)),
        }
    }
    out
}

/// Gives a call or jump through a register its target, where constants
/// loaded just before it name an executable address (`constprop`).
pub(crate) fn resolve_computed(
    program: &Program,
    instruction: &mut Instruction,
    flow: &mut flow::Flow,
    resolved: Option<crate::constprop::Resolved>,
) {
    use crate::constprop::Resolved;
    let Some(resolved) = resolved else {
        return;
    };
    // An ARM address's bit 0 selects Thumb; the instruction is at the even one.
    let thumb_bit = program.arm32();
    let address = |target: u64| if thumb_bit { target & !1 } else { target };
    let executable = |target: u64| program.mapped_end(target, true).is_some();
    match (resolved, &*flow) {
        (Resolved::Call(target), flow::Flow::Next) if executable(address(target)) => {
            *flow = flow::Flow::Call(address(target));
            instruction.target = Some(address(target));
            instruction.reference_kind = ReferenceKind::Call;
        }
        (Resolved::LinkedJump(target), flow::Flow::Jump(jump)) if target == *jump => {
            *flow = flow::Flow::Call(target);
            instruction.reference_kind = ReferenceKind::Call;
        }
        // A branch to the next instruction reads as a skip within it, or as
        // a predicated branch.
        (Resolved::LinkedJump(target), flow::Flow::Next | flow::Flow::Conditional(_))
            if target == instruction.address + instruction.bytes.len() as u64 =>
        {
            *flow = flow::Flow::Call(target);
            instruction.target = Some(target);
            instruction.reference_kind = ReferenceKind::Call;
        }
        (Resolved::Jump(target), flow::Flow::Indirect) if executable(address(target)) => {
            *flow = flow::Flow::Jump(address(target));
            instruction.target = Some(address(target));
            instruction.reference_kind = ReferenceKind::Branch;
        }
        // A table is believed only when every entry names executable code.
        (Resolved::Table { targets, bytes }, flow::Flow::Indirect)
            if !targets.is_empty() && targets.iter().all(|t| executable(address(*t))) =>
        {
            let mut targets: Vec<u64> = targets.into_iter().map(address).collect();
            targets.sort_unstable();
            targets.dedup();
            *flow = flow::Flow::Table(std::sync::Arc::new(flow::Table { targets, bytes }));
        }
        _ => {}
    }
}

/// Reads the image's integers for `constprop`: `size` bytes at an address.
pub(crate) fn memory_reader(program: &Program) -> impl Fn(u64, u64) -> Option<u64> + '_ {
    move |address, size| {
        if size == 0 || size > 8 {
            return None;
        }
        let bytes: Option<Vec<u8>> = (0..size)
            .map(|o| program.byte_at(address.checked_add(o)?))
            .collect();
        kirin_domain::data::Scalar::Unsigned(size as u8).read(&bytes?, program.layout)
    }
}

/// What a decode produced besides the updated program.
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

pub(crate) struct Decoded {
    pub notes: Vec<String>,
    /// Where a raw image's gap crawl ran out of budget: the rest of that gap
    /// is still to be read.
    pub crawl_stop: Option<u64>,
}

/// A computed jump's table: its bytes and the targets it names.
struct Table {
    bytes: Range<u64>,
    targets: Vec<u64>,
}

/// Targets of a computed jump through a table. Two forms need no data flow:
/// absolute code addresses, named by the pointer-sized read at or just before
/// the jump, whose entries run while they are decoded instruction starts in
/// the function's extent; and byte or halfword offsets right after the jump
/// that the jump itself reads, counted in halfwords from the table (Thumb
/// `tbb`/`tbh`), which end where the first target begins. Other offset
/// tables are not resolved.
fn jump_table(
    program: &Program,
    decoded: &BTreeMap<u64, (Instruction, flow::Flow)>,
    jump: u64,
    extent: Range<u64>,
) -> Option<Table> {
    if let Some(table) = offset_table(program, decoded, jump, &extent) {
        return Some(table);
    }
    let width = u64::from(program.layout.pointer_bytes);
    let mut cursor = Some(jump);
    let mut table = None;
    for _ in 0..4 {
        let Some((instruction, _)) = cursor.and_then(|a| decoded.get(&a)) else {
            break;
        };
        table = instruction
            .memory_references
            .iter()
            .find(|r| r.kind == ReferenceKind::Read && u64::from(r.size) == width)
            .map(|r| r.address);
        if table.is_some() {
            break;
        }
        cursor = decoded
            .range(..instruction.address)
            .next_back()
            .filter(|(a, (i, _))| **a + i.bytes.len() as u64 == instruction.address)
            .map(|(a, _)| *a);
    }
    let table = table?;
    let mut targets = Vec::new();
    for index in 0..1024 {
        let entry = table + index * width;
        let bytes: Option<Vec<u8>> = (0..width).map(|o| program.byte_at(entry + o)).collect();
        let Some(value) =
            bytes.and_then(|b| kirin_domain::data::Scalar::Pointer.read(&b, program.layout))
        else {
            break;
        };
        if !extent.contains(&value) || !decoded.contains_key(&value) {
            break;
        }
        targets.push(value);
    }
    (!targets.is_empty()).then(|| Table {
        bytes: table..table + targets.len() as u64 * width,
        targets,
    })
}

fn offset_table(
    program: &Program,
    decoded: &BTreeMap<u64, (Instruction, flow::Flow)>,
    jump: u64,
    extent: &Range<u64>,
) -> Option<Table> {
    let (instruction, _) = decoded.get(&jump)?;
    let table = jump + instruction.bytes.len() as u64;
    let width = instruction
        .memory_references
        .iter()
        .find(|r| r.kind == ReferenceKind::Read && r.address == table && matches!(r.size, 1 | 2))
        .map(|r| u64::from(r.size))?;
    let read = |address: u64| -> Option<u64> {
        let bytes: Option<Vec<u8>> = (0..width).map(|o| program.byte_at(address + o)).collect();
        kirin_domain::data::Scalar::Unsigned(width as u8).read(&bytes?, program.layout)
    };
    let mut targets = Vec::new();
    let mut end = u64::MAX;
    let mut entry = table;
    while entry + width <= end && targets.len() < 1024 {
        let target = table + 2 * read(entry)?;
        if target < entry + width || !extent.contains(&target) {
            break;
        }
        end = end.min(target);
        targets.push(target);
        entry += width;
    }
    (!targets.is_empty()).then_some(Table {
        bytes: table..entry,
        targets,
    })
}

/// Alignment filler between functions, which no function starts at.
fn padding(instruction: &Instruction) -> bool {
    filler(instruction) || instruction.bytes.iter().all(|byte| *byte == 0)
}

/// An instruction that only fills space. Zero words are not included: they
/// are also data, such as a literal pool's.
fn filler(instruction: &Instruction) -> bool {
    let mnemonic = instruction.mnemonic.to_ascii_lowercase();
    mnemonic.starts_with("nop") || mnemonic == "int3" || mnemonic == "udf"
}

/// Engine calls and time a job may spend resuming decoding past bytes a
/// linear pass stopped at or misread. Functions it does not reach in that
/// budget are left as they were for a later job. The calls are the bound;
/// the time (16 windows of half a second, niced on a busy machine) only
/// stops runs that are all slow, since a job stopped by it fails for good.
const MAX_RESUMES: usize = 16;
const RESUME_TIME: Duration = Duration::from_secs(8);
const RESUME_WINDOW: u64 = 4096;

struct Reach {
    instructions: Vec<Instruction>,
    flows: BTreeMap<u64, flow::Flow>,
    /// Functions whose flow is fully known, with the end of their reachable code.
    extents: Vec<(u64, u64)>,
    notes: Vec<String>,
    /// The decoded part of the range: functions from here on were deferred.
    end: u64,
    /// Bytes reachable code reads or writes, start to end.
    data: BTreeMap<u64, u64>,
    /// Functions known not to return.
    noreturn: BTreeSet<u64>,
    /// Raw-image function starts that turned out to be inside another
    /// function's flow (`weak_starts`).
    absorbed: BTreeSet<u64>,
    /// The instruction set each crawled function was accepted in.
    crawled: BTreeMap<u64, Option<String>>,
    /// A crawl candidate the resume budget did not reach.
    crawl_stop: Option<u64>,
}

/// A raw image's function starts that only discovery's gap walk proposed:
/// not the entry or a seed, no call or loaded address names them, no pointer
/// in data holds them and no one named them. Discovery starts a function after each
/// return it walks past, so blocks laid out after a function's return (cold
/// paths, the rest of a predicated return) read as functions of their own.
/// Flow falling or branching conditionally into one continues the
/// function; a jump or a call still enters it.
fn weak_starts(program: &Program, linear: &[(Instruction, flow::Flow)]) -> BTreeSet<u64> {
    use kirin_domain::data::{DataType, Scalar};
    if program.raw_image.is_none() {
        return BTreeSet::new();
    }
    let arm = program.arm32();
    // The entry and the user's seeds are starts by definition.
    let mut strong: BTreeSet<u64> = program
        .raw_entry()
        .into_iter()
        .chain(program.seeds.keys().copied())
        .map(|start| start & if arm { !1 } else { !0 })
        .collect();
    for instruction in program
        .instructions
        .iter()
        .chain(linear.iter().map(|(i, _)| i))
    {
        if instruction.reference_kind == ReferenceKind::Call
            && let Some(target) = instruction.target
        {
            strong.insert(target);
        }
        for reference in &instruction.memory_references {
            if reference.kind == ReferenceKind::Address {
                strong.insert(reference.address);
            }
        }
    }
    for (_, flow) in linear {
        if let flow::Flow::Call(target) = flow {
            strong.insert(*target);
        }
    }
    for item in &program.data {
        if item.kind == DataType::Scalar(Scalar::Pointer)
            && let Some(value) = Scalar::Pointer.read(&item.bytes, program.layout)
        {
            strong.insert(if arm { value & !1 } else { value });
        }
    }
    program
        .functions
        .iter()
        .filter(|f| f.name == format!("sub_{:x}", f.start) && !strong.contains(&f.start))
        .map(|f| f.start)
        .collect()
}

/// Recursive descent from each known function start in `range`, over linear
/// decodes. Linear decoding reads embedded data such as literal pools and
/// jump tables as instructions, can fall out of step after it, and stops at
/// the first byte it cannot decode; following flow keeps only what executes,
/// resuming where a reachable address was not decoded. A function whose flow
/// cannot be followed (a computed jump, an undecodable
/// reachable byte) keeps the linear decode of its extent instead. Outside
/// function extents, objects keep linear decoding; raw images, whose
/// extents come from flow, keep only reachable code.
fn descend(
    program: &Program,
    range: Range<u64>,
    linear: &[(Instruction, flow::Flow)],
    // `range.start` is a seed outside every function (`Decoding::Seed`).
    seed: bool,
    mut resume: impl FnMut(u64, Option<&str>) -> Result<Option<Vec<(Instruction, flow::Flow)>>>,
) -> Result<Reach> {
    // Decodes per instruction set: a function in another mode than the
    // linear pass's is read from its own resumed passes.
    let pass_isa = crate::isa::at(program, range.start);
    let mut candidates: BTreeMap<Option<String>, BTreeMap<u64, (Instruction, flow::Flow)>> =
        BTreeMap::new();
    candidates.insert(
        pass_isa.clone(),
        linear
            .iter()
            .map(|(i, f)| (i.address, (i.clone(), f.clone())))
            .collect(),
    );
    let mut undecodable: BTreeSet<(Option<String>, u64)> = BTreeSet::new();
    let mut functions: Vec<_> = program
        .functions
        .iter()
        .filter(|f| range.contains(&f.start))
        .map(|f| {
            (
                f.start,
                f.end.min(range.end),
                crate::isa::at(program, f.start),
            )
        })
        .collect();
    functions.sort_unstable();
    if functions.is_empty() {
        functions.push((range.start, range.end, pass_isa.clone()));
    }
    let weak = weak_starts(program, linear);
    // A raw image's extents are the engine's guesses or earlier flow, so each
    // function may reach up to the next one it cannot continue into; what it
    // does not reach is crawled.
    // The user's seeds are flow roots too: one inside a function's extent
    // is decoded as part of it. So are the entries other code jumps to
    // inside a function's unwind extent (`Program::inner_entries`).
    let roots: BTreeSet<u64> = program
        .seeds
        .keys()
        .chain(&program.inner_entries)
        .copied()
        .collect();
    if program.raw_image.is_some() {
        // Free seeds' code belongs to no function: none reaches past one.
        let starts: Vec<u64> = program
            .functions
            .iter()
            .map(|f| f.start)
            .filter(|s| !weak.contains(s))
            .chain(free_seeds(program))
            .collect();
        for (start, bound, _) in &mut functions {
            let next = starts
                .iter()
                .copied()
                .filter(|s| s > start)
                .min()
                .unwrap_or(u64::MAX);
            *bound = next.min(range.end).max(*bound);
        }
    }
    // Bytes reachable code reads or writes are data, even where flow seems to
    // fall into them, as after a call that does not return. Learning them can
    // change what is reachable, so descend again until they settle.
    let mut data: BTreeMap<u64, u64> = BTreeMap::new();
    let in_data = |data: &BTreeMap<u64, u64>, start: u64, end: u64| {
        data.range(..end)
            .next_back()
            .is_some_and(|(_, e)| *e > start)
    };
    // Linear instructions wholly inside `start..end`, so a fallback cannot
    // overlap the next function's entry.
    let linear_in = |start: u64, end: u64| {
        let first = linear.partition_point(|(i, _)| i.address < start);
        linear[first..]
            .iter()
            .take_while(move |(i, _)| i.address + i.bytes.len() as u64 <= end)
    };
    let mut rounds = 0;
    // Where the resume budget ran out; later functions are left for another job.
    let mut limit = range.end;
    let raw = program.raw_image.is_some();
    let strings: BTreeMap<u64, u64> = program
        .evidence
        .strings
        .iter()
        .map(|s| (s.address, s.address.saturating_add(s.length)))
        .collect();
    // Where decoding can go on after a function's reachable code: past
    // padding and data its code reads, at a decoded instruction no function
    // reached.
    let gap = |decoded: &BTreeMap<u64, (Instruction, flow::Flow)>,
               data: &BTreeMap<u64, u64>,
               kept: &BTreeMap<u64, Instruction>,
               mut cursor: u64,
               bound: u64| {
        while cursor < bound {
            if let Some((_, end)) = data.range(..=cursor).next_back()
                && *end > cursor
            {
                cursor = *end;
                continue;
            }
            if kept.contains_key(&cursor) {
                return None;
            }
            // Where this mode's pass stopped, another mode may go on.
            let Some((instruction, _)) = decoded.get(&cursor) else {
                return Some(cursor);
            };
            if !padding(instruction) {
                return Some(cursor);
            }
            cursor += instruction.bytes.len() as u64;
        }
        None
    };
    // Functions whose flow never returns; a call to one does not fall through.
    // What is learned here changes what other functions reach, so it joins
    // the rounds below.
    let mut noreturn: BTreeSet<u64> = program
        .functions
        .iter()
        .filter(|f| f.noreturn)
        .map(|f| f.start)
        .collect();
    // Function starts, and the targets of direct calls seen so far: flow
    // reaching one of these from another function enters a different
    // function, as after a call that does not return.
    let mut entries: BTreeSet<u64> = program
        .functions
        .iter()
        .map(|f| f.start)
        .filter(|s| !weak.contains(s))
        .collect();
    let mut crawled: BTreeMap<u64, Option<String>> = BTreeMap::new();
    let mut crawl_stop = None;
    let (mut kept, mut flows, extents, notes) = 'settle: loop {
        let mut learned = false;
        let mut kept: BTreeMap<u64, Instruction> = BTreeMap::new();
        let mut flows = BTreeMap::new();
        let mut extents = Vec::new();
        let mut notes = Vec::new();
        // Known functions, and after each the speculative ones a raw image's
        // gap crawl finds in the rest of its extent: engine extents there come
        // from a gap walk, not from objects, and often span several functions.
        let mut work: Vec<_> = functions
            .iter()
            .map(|(start, bound, isa)| (*start, *bound, isa.clone(), false))
            .collect();
        let mut index = 0;
        // Crawled starts already tried in the other ARM mode.
        // Candidates retried in the other mode, lifted from their own start.
        let mut fresh: BTreeSet<(Option<String>, u64)> = BTreeSet::new();
        while index < work.len() {
            let (start, bound, isa, speculative) = work[index].clone();
            index += 1;
            if start >= limit {
                break;
            }
            let decoded = candidates.entry(isa.clone()).or_default();
            let mut pending = vec![start];
            if !speculative && bound > start {
                pending.extend(roots.range(start + 1..bound));
            }
            let mut seen = BTreeSet::new();
            let mut crawl_resumes = 0;
            // Weak starts reached by a jump or after a call, and by flow
            // that continues into them.
            let mut entered = BTreeSet::new();
            let mut continued = BTreeSet::new();
            // Flow falls or branches conditionally into another function's
            // entry, which a crawled candidate's must not.
            let mut falls_into = false;
            // Reachable bytes did not decode, or the job ran out of budget.
            let mut missing = false;
            let mut indirect = false;
            // Flow leaves executable memory or falls off the extent's end,
            // which code does not do.
            let mut escaped = false;
            // A path returns, tail-calls or leaves by a computed jump.
            let mut returns = false;
            let mut tables = Vec::new();
            while let Some(address) = pending.pop() {
                let enters = entries.contains(&address)
                    || (weak.contains(&address)
                        && entered.contains(&address)
                        && !continued.contains(&address));
                if address != start && enters && (start..bound).contains(&address) {
                    falls_into |= continued.contains(&address);
                    // Entering another function: it returns for this one
                    // unless it is known not to.
                    returns |= !noreturn.contains(&address);
                    continue;
                }
                if address < start
                    || address >= bound
                    || in_data(&data, address, address + 1)
                    || !seen.insert(address)
                {
                    continue;
                }
                if !decoded.contains_key(&address) && !undecodable.contains(&(isa.clone(), address))
                {
                    // The crawl reads little beyond what is already decoded: a
                    // candidate's entry and two more windows its flow reaches,
                    // and a rejected candidate ends the crawl.
                    if speculative && address != start {
                        if crawl_resumes == 2 {
                            missing = true;
                            break;
                        }
                        crawl_resumes += 1;
                    }
                    let more = match resume(address, isa.as_deref()) {
                        Err(Error::Cancelled) => return Err(Error::Cancelled),
                        // A failed resume reads as bytes that do not decode here.
                        Err(_) => Some(vec![]),
                        Ok(more) => more,
                    };
                    match more {
                        Some(more) if more.first().is_some_and(|(i, _)| i.address == address) => {
                            // A retried candidate's own lift replaces what a
                            // run from elsewhere read past it.
                            let replace = fresh.contains(&(isa.clone(), address));
                            for (instruction, flow) in more {
                                if replace {
                                    decoded.insert(instruction.address, (instruction, flow));
                                } else {
                                    decoded
                                        .entry(instruction.address)
                                        .or_insert((instruction, flow));
                                }
                            }
                        }
                        Some(_) => {
                            undecodable.insert((isa.clone(), address));
                        }
                        // The first function always finishes, so every job progresses.
                        None if start == work[0].0 => {
                            missing = true;
                            break;
                        }
                        None => {
                            if speculative {
                                crawl_stop = Some(start);
                            }
                            limit = start;
                            break;
                        }
                    }
                }
                let Some((instruction, flow)) = decoded.get(&address) else {
                    missing = true;
                    break;
                };
                let next = address + instruction.bytes.len() as u64;
                let falls = match flow {
                    flow::Flow::Call(target) => !noreturn.contains(target),
                    flow::Flow::Next
                    | flow::Flow::Conditional(_)
                    | flow::Flow::ConditionalReturn => true,
                    _ => false,
                };
                match flow {
                    flow::Flow::Stop | flow::Flow::ConditionalReturn | flow::Flow::Indirect => {
                        returns = true
                    }
                    flow::Flow::Jump(target) | flow::Flow::Conditional(target)
                        if !(start..bound).contains(target) && !noreturn.contains(target) =>
                    {
                        returns = true
                    }
                    _ => {}
                }
                if falls && next >= bound {
                    escaped = true;
                }
                if let flow::Flow::Jump(target)
                | flow::Flow::Conditional(target)
                | flow::Flow::Call(target) = flow
                    && program.mapped_end(*target, true).is_none()
                {
                    escaped = true;
                }
                match flow {
                    flow::Flow::Stop => {}
                    flow::Flow::Jump(target) => {
                        entered.insert(*target);
                        pending.push(*target)
                    }
                    flow::Flow::Conditional(target) => {
                        continued.extend([*target, next]);
                        pending.extend([*target, next])
                    }
                    flow::Flow::Call(target) if !falls => {
                        entries.insert(*target);
                    }
                    flow::Flow::Call(target) => {
                        entries.insert(*target);
                        entered.insert(next);
                        pending.push(next)
                    }
                    flow::Flow::Next | flow::Flow::ConditionalReturn => {
                        continued.insert(next);
                        pending.push(next)
                    }
                    flow::Flow::Table(table) => {
                        continued.extend(table.targets.iter().copied());
                        pending.extend(table.targets.iter().copied());
                        tables.extend(table.bytes.iter().filter(|r| !r.is_empty()).cloned());
                    }
                    // Other paths still show how far the function reaches.
                    flow::Flow::Indirect => {
                        indirect = true;
                        if let Some(table) = jump_table(program, decoded, address, start..bound) {
                            pending.extend(table.targets);
                            tables.push(table.bytes);
                        }
                    }
                }
            }
            if start >= limit {
                break;
            }
            // A resolved table is data, though it sits among the code.
            for table in tables {
                let entry = data.entry(table.start).or_insert(table.end);
                *entry = (*entry).max(table.end);
            }
            // Two reachable readings of the same bytes cannot both be listed.
            let mut reached: Vec<_> = seen
                .iter()
                .filter_map(|a| decoded.get(a))
                .filter(|(i, _)| !in_data(&data, i.address, i.address + i.bytes.len() as u64))
                .collect();
            reached.sort_by_key(|(i, _)| i.address);
            let overlapping = reached
                .windows(2)
                .any(|pair| pair[0].0.address + pair[0].0.bytes.len() as u64 > pair[1].0.address);
            let end = reached
                .last()
                .map_or(start, |(i, _)| i.address + i.bytes.len() as u64);
            let accepted = if speculative {
                // A crawled function must read as one: every reachable byte
                // decoded, flow that stays in code and ends, nothing claimed,
                // and mostly not text. String scans also match short runs of
                // instruction bytes, so a few such matches do not count. The
                // first candidate that fails ends the crawl.
                let size: u64 = reached.iter().map(|(i, _)| i.bytes.len() as u64).sum();
                let text: u64 = reached
                    .iter()
                    .filter(|(i, _)| in_data(&strings, i.address, i.address + i.bytes.len() as u64))
                    .map(|(i, _)| i.bytes.len() as u64)
                    .sum();
                !missing
                    && !overlapping
                    && !escaped
                    && !falls_into
                    && !reached.is_empty()
                    // A computed jump that is nearly all there is reads as
                    // other bytes misread (a predicated write to the PC).
                    && !(indirect && reached.len() < 3)
                    && text * 2 < size
                    && reached.iter().all(|(i, _)| !kept.contains_key(&i.address))
            } else if seed {
                // A seed's code is what its flow reaches, however far that
                // is; the rest stays undecoded.
                if missing {
                    notes.push(format!(
                        "Code from 0x{start:x} reaches bytes that do not decode"
                    ));
                }
                !overlapping
            } else {
                // A raw image's computed jump bounds its function by the
                // other paths; an object's extent comes from its symbols.
                !missing && !overlapping && (!indirect || raw)
            };
            if accepted && !missing && !returns && noreturn.insert(start) {
                learned = true;
            }
            if accepted {
                extents.push((start, end));
                if speculative {
                    crawled.insert(start, isa.clone());
                }
                // Code a computed jump reaches is not known: read the span
                // linearly where that agrees with the reachable code.
                let filled: Vec<_> = if indirect {
                    let mut run = Vec::new();
                    let mut cursor = start;
                    while let Some((instruction, flow)) = decoded.get(&cursor)
                        && cursor < end
                    {
                        run.push((instruction, flow));
                        cursor += instruction.bytes.len() as u64;
                    }
                    let agrees = cursor >= end
                        && reached
                            .iter()
                            .all(|(i, _)| run.iter().any(|(r, _)| r.address == i.address));
                    if agrees {
                        run.into_iter()
                            .filter(|(i, _)| {
                                !kept.contains_key(&i.address)
                                    && !in_data(&data, i.address, i.address + i.bytes.len() as u64)
                            })
                            .collect()
                    } else {
                        reached.iter().map(|(i, f)| (i, f)).collect()
                    }
                } else {
                    reached.iter().map(|(i, f)| (i, f)).collect()
                };
                for (instruction, flow) in filled {
                    flows.insert(instruction.address, flow.clone());
                    kept.insert(instruction.address, instruction.clone());
                }
                if raw && let Some(next) = gap(decoded, &data, &kept, end, bound) {
                    // Where an image mixes instruction sets, the bytes
                    // suggest the next function's.
                    let mode = crate::isa::guess_at(program, next, bound).or(isa.clone());
                    work.insert(index, (next, bound, mode, true));
                }
            } else if speculative
                && program.arm32()
                && let Some(retry) = [
                    Some(
                        match isa.as_deref() {
                            Some("thumb") => "arm",
                            _ => "thumb",
                        }
                        .to_owned(),
                    ),
                    isa.clone(),
                ]
                .into_iter()
                // ARM instructions are word-aligned: an ARM function cannot
                // start between words.
                .filter(|mode| mode.as_deref() != Some("arm") || start.is_multiple_of(4))
                .find(|mode| !fresh.contains(&(mode.clone(), start)))
            {
                // Mixed images put ARM and Thumb functions side by side, and
                // the bytes' guess reads across both: try the other mode
                // before the crawl ends, then this one again. What either
                // decoded here may come from a linear run that started
                // elsewhere and read on through code of the other mode,
                // where the engine's decode context can switch: lift the
                // candidate afresh from its own start.
                if let Some(stale) = candidates.get_mut(&retry) {
                    stale.remove(&start);
                }
                undecodable.remove(&(retry.clone(), start));
                fresh.insert((retry.clone(), start));
                work.insert(index, (start, bound, retry, true));
            } else if !speculative {
                if seen
                    .iter()
                    .any(|a| undecodable.contains(&(isa.clone(), *a)))
                {
                    notes.push(format!(
                        "Function at 0x{start:x} reaches bytes that do not decode; its extent is decoded linearly"
                    ));
                }
                if isa == pass_isa {
                    for (instruction, flow) in linear_in(start, bound) {
                        flows.insert(instruction.address, flow.clone());
                        kept.insert(instruction.address, instruction.clone());
                    }
                } else {
                    // The contiguous run its own passes decoded from the entry.
                    let mut cursor = start;
                    while let Some((instruction, flow)) = decoded.get(&cursor) {
                        let end = cursor + instruction.bytes.len() as u64;
                        if end > bound {
                            break;
                        }
                        flows.insert(cursor, flow.clone());
                        kept.insert(cursor, instruction.clone());
                        cursor = end;
                    }
                }
            }
        }

        for instruction in kept.values() {
            for reference in &instruction.memory_references {
                if matches!(reference.kind, ReferenceKind::Read | ReferenceKind::Write)
                    && reference.size > 0
                    && range.contains(&reference.address)
                {
                    let end = reference.address + u64::from(reference.size);
                    let entry = data.entry(reference.address).or_insert(end);
                    *entry = (*entry).max(end);
                }
            }
        }
        for instruction in kept.values() {
            if in_data(
                &data,
                instruction.address,
                instruction.address + instruction.bytes.len() as u64,
            ) {
                learned = true;
            }
        }
        rounds += 1;
        if !learned || rounds == 4 {
            break 'settle (kept, flows, extents, notes);
        }
    };
    // Objects keep linear code outside function extents; a seed's code is
    // only what it reaches.
    if program.raw_image.is_none() && !seed {
        let covered = |address: u64| program.function_at(address).is_some();
        // Alignment padding between a function's listed code and its symbol
        // extent's end, or more listed code, stays listed. Padding that runs
        // into bytes flow never reached would read as a missing successor.
        let ends: BTreeSet<u64> = program.functions.iter().map(|f| f.end).collect();
        let mut run: Vec<&(Instruction, flow::Flow)> = Vec::new();
        for entry in linear_in(range.start, limit) {
            let (instruction, flow) = entry;
            let address = instruction.address;
            if !covered(address) {
                flows.insert(address, flow.clone());
                kept.insert(address, instruction.clone());
                continue;
            }
            let follows = run.last().map_or_else(
                || {
                    kept.range(..address)
                        .next_back()
                        .is_some_and(|(a, i)| a + i.bytes.len() as u64 == address)
                },
                |(last, _)| last.address + last.bytes.len() as u64 == address,
            );
            if filler(instruction) && follows {
                run.push(entry);
                let end = address + instruction.bytes.len() as u64;
                if kept.contains_key(&end) || ends.contains(&end) {
                    for (instruction, flow) in run.drain(..) {
                        flows.insert(instruction.address, flow.clone());
                        kept.insert(instruction.address, instruction.clone());
                    }
                }
            } else {
                run.clear();
            }
        }
    }
    // Keep the first of any overlapping readings, so the listing stays valid.
    let mut instructions: Vec<Instruction> = Vec::with_capacity(kept.len());
    for (_, instruction) in kept {
        if instructions
            .last()
            .is_some_and(|last| last.address + last.bytes.len() as u64 > instruction.address)
        {
            flows.remove(&instruction.address);
            continue;
        }
        instructions.push(instruction);
    }
    // A weak start inside another function's reachable code is part of it.
    let absorbed: BTreeSet<u64> = weak
        .iter()
        .copied()
        .filter(|s| extents.iter().any(|(a, e)| a < s && s < e))
        .collect();
    let extents = extents
        .into_iter()
        .filter(|(start, _)| !absorbed.contains(start))
        .collect();
    Ok(Reach {
        instructions,
        flows,
        extents,
        notes,
        end: limit,
        data,
        noreturn,
        absorbed,
        crawled,
        // Past the stop, nothing was decoded; only a candidate the budget cut
        // short leaves its gap to read.
        crawl_stop: crawl_stop.filter(|stop| *stop >= limit),
    })
}

/// Instructions of a linear pass reachable from `start`, merged into ranges.
fn reachable(linear: &[(Instruction, flow::Flow)], start: u64) -> Vec<Range<u64>> {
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

/// An engine session over a verified source. Hashing and version negotiation
/// happen once, not once per function; each query then re-checks the file's
/// stamp, so results for changed bytes are never published. Only bounded jobs
/// use this API.
pub struct DecodeSession {
    kuna: Kuna,
    source: std::path::PathBuf,
    /// Content was hashed under this stamp.
    stamp: crate::source::Stamp,
    image: String,
    /// Windows to fetch ahead, in order, and how many threads fetch them.
    ahead: std::sync::Arc<Ahead>,
}

/// Starts threads fetching `ahead`'s queue until as many run as background
/// engines may. Each calls this again after every window, so a count that
/// grows (once a first engine's memory is measured) is used at once.
/// Workers stop under the queue's lock, so one that found it empty has
/// counted itself out before a new queue is set.
fn fetch_ahead(ahead: &std::sync::Arc<Ahead>, executable: &Path, cancel: &Cancellation) {
    use std::sync::atomic::Ordering;
    let spawn = {
        let queue = ahead.queue.lock().unwrap();
        let running = ahead.threads.load(Ordering::SeqCst);
        let spawn = process::background_parallelism()
            .saturating_sub(running)
            .min(queue.len());
        ahead.threads.fetch_add(spawn, Ordering::SeqCst);
        spawn
    };
    for _ in 0..spawn {
        let ahead = ahead.clone();
        let executable = executable.to_owned();
        let cancel = cancel.clone();
        std::thread::spawn(move || {
            process::yield_thread_to_foreground();
            process::fetch_ahead_here();
            loop {
                let next = {
                    let mut queue = ahead.queue.lock().unwrap();
                    let next = if cancel.is_cancelled() {
                        None
                    } else {
                        queue.pop_front()
                    };
                    if next.is_none() {
                        ahead.threads.fetch_sub(1, Ordering::SeqCst);
                    }
                    next
                };
                let Some((key, args, window, facts)) = next else {
                    break;
                };
                let args: Vec<&OsStr> = args.iter().map(OsString::as_os_str).collect();
                windows::prefetch(key, &cancel, || {
                    run_window(&executable, &args, &cancel, true, &facts, &window)
                });
                fetch_ahead(&ahead, &executable, &cancel);
            }
        });
    }
}

/// A window to fetch ahead: its key, engine arguments, range, and the
/// facts its conversion reads.
type Prefetch = (
    windows::Key,
    Vec<OsString>,
    Range<u64>,
    std::sync::Arc<Program>,
);

#[derive(Default)]
struct Ahead {
    queue: std::sync::Mutex<std::collections::VecDeque<Prefetch>>,
    threads: std::sync::atomic::AtomicUsize,
}

impl DecodeSession {
    pub fn new(source: &Path, program: &Program, cancel: &Cancellation) -> Result<Self> {
        let kuna = Kuna::discover();
        kuna.version(cancel)?;
        let stamp = crate::source::verified_stamp(source, program.source_identity(), cancel)?;
        Ok(Self {
            kuna,
            source: source.into(),
            stamp,
            image: program.image.clone(),
            ahead: Default::default(),
        })
    }
    fn unchanged(&self) -> Result<()> {
        if crate::source::Stamp::read(&self.source)? != self.stamp {
            return Err(crate::source::changed());
        }
        Ok(())
    }
    pub fn discover_strings(&self, program: &mut Program, cancel: &Cancellation) -> Result<()> {
        let engine = crate::container::input(&self.source, program, cancel)?;
        let bytes = process::run_output_with_priority(
            &self.kuna.executable,
            &[
                OsStr::new("strings"),
                engine.path.as_os_str(),
                OsStr::new("--encoding"),
                OsStr::new("all"),
                OsStr::new("--no-xrefs"),
                OsStr::new("--json"),
            ]
            .into_iter()
            .chain(engine.args())
            .collect::<Vec<_>>(),
            cancel,
            Duration::from_secs(10),
            true,
        )?;
        let strings: wire::Strings = serde_json::from_slice(&process::checked_output(bytes)?)?;
        self.unchanged()?;
        crate::image::add_strings(program, strings.strings)?;
        program.revision += 1;
        Ok(())
    }
    /// Runs discovery again with `seeds` as declared entries (ARM code
    /// pointers keep their Thumb bit), and adds the functions it finds that
    /// start in executable memory outside every known function. Returns their
    /// starts; their extents are discovery's, bounded by the next function.
    /// `accept` limits where a new function may start.
    pub fn discover_functions(
        &self,
        program: &mut Program,
        seeds: &[u64],
        accept: &dyn Fn(u64) -> bool,
        cancel: &Cancellation,
    ) -> Result<Vec<u64>> {
        if program.image != self.image {
            return Err(Error::Protocol("Different analysis image".into()));
        }
        if seeds.is_empty() {
            return Ok(vec![]);
        }
        let engine = crate::container::input(&self.source, program, cancel)?;
        let mut list = tempfile::NamedTempFile::new()?;
        for seed in seeds {
            writeln!(list, "0x{seed:x}")?;
        }
        list.flush()?;
        let mut declared = OsString::from("@");
        declared.push(list.path());
        let output = process::run_output_with_priority(
            &self.kuna.executable,
            &[
                OsStr::new("functions"),
                engine.path.as_os_str(),
                OsStr::new("--json"),
                OsStr::new("--define-function"),
                &declared,
            ]
            .into_iter()
            .chain(engine.args())
            .collect::<Vec<_>>(),
            cancel,
            Duration::from_secs(60),
            true,
        )?;
        let inventory: wire::Inventory = serde_json::from_slice(&process::checked_output(output)?)?;
        self.unchanged()?;
        if let Some(error) = inventory.error {
            return Err(Error::Engine(error));
        }
        let mut added = Vec::new();
        for function in inventory.functions {
            let start = function.address;
            let known = program
                .functions
                .iter()
                .any(|f| f.start <= start && start < f.end.max(f.start + 1));
            let inside_instruction = {
                let next = program.instructions.partition_point(|i| i.address <= start);
                program.instructions[..next]
                    .last()
                    .is_some_and(|i| i.address < start && start < i.address + i.bytes.len() as u64)
            };
            let Some(mapped) = program.mapped_end(start, true) else {
                continue;
            };
            if known || inside_instruction || !accept(start) {
                continue;
            }
            let next = program
                .functions
                .iter()
                .map(|f| f.start)
                .chain(free_seeds(program))
                .filter(|s| *s > start)
                .min()
                .unwrap_or(u64::MAX);
            let end = start
                .saturating_add(function.size.max(1))
                .min(mapped)
                .min(next);
            // An ARM seed with the Thumb bit names a Thumb function.
            let isa = crate::isa::seed(program, seeds, start);
            let name_source =
                crate::identify::engine_name_source(&program.labels, start, &function.name);
            program.functions.push(kirin_domain::program::Function {
                name: function.name,
                start,
                end,
                blocks: vec![],
                isa,
                noreturn: false,
                name_source,
            });
            added.push(start);
        }
        if !added.is_empty() {
            program.functions.sort_by_key(|f| f.start);
            program.revision += 1;
        }
        Ok(added)
    }
    pub fn verify(&self, program: &Program) -> Result<()> {
        if program.image != self.image {
            return Err(Error::Protocol("Different analysis image".into()));
        }
        self.unchanged()
    }
    pub fn decode_function(
        &self,
        program: &mut Program,
        address: u64,
        cancel: &Cancellation,
    ) -> Result<Vec<String>> {
        if program.image != self.image {
            return Err(Error::Protocol("Different analysis image".into()));
        }
        let function = program
            .functions
            .iter()
            .find(|f| f.start == address)
            .ok_or_else(|| Error::Protocol("Unknown function".into()))?;
        if function.end - function.start > LARGEST_FUNCTION {
            return Err(Error::Unsupported("Function exceeds the automatic 1 MiB job budget; use manual disassembly for a bounded range".into()));
        }
        let range = function.start..function.end;
        self.decode_functions(program, range, cancel)
            .map(|(notes, _)| notes)
    }
    pub fn decode_range(
        &self,
        program: &mut Program,
        range: Range<u64>,
        cancel: &Cancellation,
    ) -> Result<Vec<String>> {
        if program.image != self.image {
            return Err(Error::Protocol("Different analysis image".into()));
        }
        if range.end.saturating_sub(range.start) > 64 * 1024 {
            return Err(Error::Unsupported("Function exceeds the automatic 64 KiB job budget; disassemble a smaller range manually".into()));
        }
        let notes = self
            .kuna
            .decode_range_mut(&self.source, program, range, cancel, true, Decoding::Linear)?
            .notes;
        self.unchanged()?;
        Ok(notes)
    }
    /// Decode adjacent known functions as one job. Unlike `decode_range`, raw
    /// image function extents may shrink to their reachable code. Returns
    /// the notes, and where a raw image's gap crawl ran out of budget: the
    /// rest of that gap is for another job.
    /// Moves the background engine count by what fetching saw since the
    /// last call: once per batch.
    pub fn adjust_engines(&self) {
        let (analysis_waited, windows_waited) = windows::signals();
        process::adjust_background(analysis_waited, windows_waited);
    }

    pub fn decode_functions(
        &self,
        program: &mut Program,
        range: Range<u64>,
        cancel: &Cancellation,
    ) -> Result<(Vec<String>, Option<u64>)> {
        if program.image != self.image {
            return Err(Error::Protocol("Different analysis image".into()));
        }
        // A job of several functions stays within 64 KiB; one function may
        // be larger (generated or heavily inlined code: Rust's run to
        // 100 KiB and more), in one window the engine's output split
        // reads as it would a smaller one.
        let size = range.end.saturating_sub(range.start);
        let first = program.functions.partition_point(|f| f.start < range.start);
        let alone = program.functions[first..]
            .get(1)
            .is_none_or(|next| next.start >= range.end);
        if size > LARGEST_FUNCTION || (size > 64 * 1024 && !alone) {
            return Err(Error::Unsupported("Function exceeds the automatic 1 MiB job budget; disassemble a smaller range manually".into()));
        }
        let decoded = self.kuna.decode_range_mut(
            &self.source,
            program,
            range,
            cancel,
            true,
            Decoding::Functions,
        )?;
        self.unchanged()?;
        Ok((decoded.notes, decoded.crawl_stop))
    }
    /// Fetches ahead the first engine window of each job in `jobs` (as
    /// `decode_functions` or `decode_seed` would read it), in order, on as
    /// many threads as background engines may run at once, and returns.
    /// The list replaces the previous call's. Jobs read the windows from the
    /// window cache, or wait for one still being fetched; a job predicted
    /// wrongly costs an engine run, never a different result.
    pub fn prefetch(&self, program: &Program, jobs: &[Range<u64>], cancel: &Cancellation) {
        if program.image != self.image || jobs.is_empty() {
            return;
        }
        let Ok(engine) = crate::container::decode_input(&self.source, program, cancel) else {
            return;
        };
        // Prefetch threads convert what they fetch, reading these facts.
        let facts = std::sync::Arc::new(program.facts());
        let windows: std::collections::VecDeque<_> = jobs
            .iter()
            .filter(|job| {
                job.end.saturating_sub(job.start) <= LARGEST_FUNCTION
                    && program.contains_range(job)
                    && !program
                        .analysis_exclusions
                        .iter()
                        .any(|range| range.start < job.end && job.start < range.end)
            })
            .filter_map(|job| {
                // As `decode_range_mut` chooses a flow job's first window.
                let window = if program.raw_image.is_some() {
                    job.start..job.end.min(job.start.saturating_add(16 * 1024))
                } else {
                    job.clone()
                };
                let isa = crate::isa::at(program, job.start);
                let engine = engine.window(&window, cancel).ok()?;
                let args = window_args(
                    &engine,
                    program,
                    window.clone(),
                    isa.as_deref(),
                    lifts_past(program),
                );
                let borrowed: Vec<&OsStr> = args.iter().map(OsString::as_os_str).collect();
                let key = windows::key(&self.kuna.executable, &engine.path, &borrowed)?;
                Some((key, args, window, facts.clone()))
            })
            .collect();
        windows::keep_predicted(
            &windows
                .iter()
                .map(|(key, ..)| key.clone())
                .collect::<Vec<_>>(),
        );
        {
            *self.ahead.queue.lock().unwrap() = windows;
        }
        fetch_ahead(&self.ahead, &self.kuna.executable, cancel);
    }
    /// Decode by control flow from `range.start`, a seed outside every
    /// function, up to `range.end`. Its code belongs to no function; calls
    /// still name functions, and a raw image's crawl goes on after it.
    pub fn decode_seed(
        &self,
        program: &mut Program,
        range: Range<u64>,
        cancel: &Cancellation,
    ) -> Result<(Vec<String>, Option<u64>)> {
        if program.image != self.image {
            return Err(Error::Protocol("Different analysis image".into()));
        }
        if range.end.saturating_sub(range.start) > 64 * 1024 {
            return Err(Error::Unsupported("Function exceeds the automatic 64 KiB job budget; disassemble a smaller range manually".into()));
        }
        let decoded = self.kuna.decode_range_mut(
            &self.source,
            program,
            range,
            cancel,
            true,
            Decoding::Seed,
        )?;
        self.unchanged()?;
        Ok((decoded.notes, decoded.crawl_stop))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn instruction_growth_is_bounded_and_failure_preserves_the_inventory() {
        let instruction = kirin_domain::program::sample().instructions.remove(0);
        let mut instructions: kirin_domain::program::Instructions =
            vec![instruction; 50_000].into();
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
    fn split_windows_rewrite_their_range_and_limits() {
        let args = [
            "raw-pcode",
            "input.elf",
            "0x1000-0x11000",
            "--count",
            "65536",
            "--bytes",
            "65536",
            "--json",
            "--isa",
            "thumb",
        ]
        .map(OsStr::new);
        let split = with_range(&args, &(0x1000..0x9000));
        assert_eq!(
            split,
            [
                "raw-pcode",
                "input.elf",
                "0x1000-0x9000",
                "--count",
                "32768",
                "--bytes",
                "32768",
                "--json",
                "--isa",
                "thumb",
            ]
            .map(OsString::from)
        );
    }
    #[test]
    fn reachable_code_follows_fallthrough_and_jumps_but_not_past_stops() {
        use flow::Flow;
        let at = |address: u64, flow: Flow| {
            (
                Instruction {
                    address,
                    bytes: vec![0; 2].into(),
                    mnemonic: "op".into(),
                    operands: "".into(),
                    target: None,
                    reference_kind: ReferenceKind::Unknown,
                    memory_references: Default::default(),
                },
                flow,
            )
        };
        // 0: cond -> 8; 2: next; 4: stop; 6: unreachable; 8: call; 10: jump -> 2.
        let linear = [
            at(0, Flow::Conditional(8)),
            at(2, Flow::Next),
            at(4, Flow::Stop),
            at(6, Flow::Next),
            at(8, Flow::Call(0x100)),
            at(10, Flow::Jump(2)),
            at(12, Flow::Next),
        ];
        assert_eq!(reachable(&linear, 0), vec![0..6, 8..12]);
        // 10 jumps back to 2, which runs to the stop at 4.
        assert_eq!(reachable(&linear, 6), vec![2..12]);
        assert!(reachable(&linear, 1).is_empty());
    }

    #[test]
    fn raw_descent_crawls_gaps_infers_noreturn_and_reads_offset_tables() {
        use flow::Flow::*;
        let mut program = kirin_domain::program::sample();
        program.raw_image = Some(kirin_domain::raw_image::RawImage::whole_file(
            "x86:LE:64:default:gcc",
            "",
            0x1000,
            0x100,
        ));
        program.analysis = Some(kirin_domain::analysis::AnalysisOptions {
            entry: Some(0x1000),
            ..Default::default()
        });
        // The engine's extent runs over the whole region.
        program.functions = vec![kirin_domain::program::Function {
            name: "start".into(),
            start: 0x1000,
            end: 0x1080,
            blocks: vec![],
            isa: None,
            noreturn: false,
            name_source: Default::default(),
        }]
        .into();
        let instruction = |address, mnemonic: &str| Instruction {
            address,
            bytes: vec![1; 4].into(),
            mnemonic: mnemonic.into(),
            operands: "".into(),
            target: None,
            reference_kind: ReferenceKind::Unknown,
            memory_references: Default::default(),
        };
        let flows = BTreeMap::from([
            // Calls 0x1018 and returns, then alignment padding.
            (0x1004, Call(0x1018)),
            (0x1008, Stop),
            // Spins forever, so it does not return.
            (0x1010, Jump(0x1010)),
            // Calls it, so does not return either: 0x1018 is not its code.
            (0x1014, Call(0x1010)),
            (0x1018, Stop),
        ]);
        // From 0x101c, bytes that decode but run off the region's end.
        let linear: Vec<_> = (0x1000..0x1080)
            .step_by(4)
            .map(|a| {
                let mnemonic = if a == 0x100c { "nop" } else { "op" };
                (
                    instruction(a, mnemonic),
                    flows.get(&a).cloned().unwrap_or(Next),
                )
            })
            .collect();
        let none = |_, _: Option<&str>| -> Result<Option<Vec<_>>> { Ok(Some(vec![])) };
        let reach = descend(&program, 0x1000..0x1080, &linear, false, none).unwrap();
        assert_eq!(
            reach.extents,
            [
                (0x1000, 0x100c),
                (0x1010, 0x1014),
                (0x1014, 0x1018),
                (0x1018, 0x101c)
            ]
        );
        assert_eq!(reach.noreturn, BTreeSet::from([0x1010, 0x1014]));
        assert!(reach.instructions.iter().all(|i| i.address < 0x101c));

        // A halfword offset table right after a computed jump: its targets
        // are code of the same function, and the table is data.
        let mut flows = BTreeMap::from([(0x1000, Indirect), (0x100c, Stop), (0x1010, Stop)]);
        flows.insert(0x1014, Stop);
        let mut linear: Vec<_> = (0x1000..0x1080)
            .step_by(4)
            .map(|a| (instruction(a, "op"), flows.get(&a).cloned().unwrap_or(Next)))
            .collect();
        linear[0].0.memory_references.push(MemoryReference {
            address: 0x1004,
            kind: ReferenceKind::Read,
            size: 2,
        });
        program.memory = vec![kirin_domain::program::MemoryBlock {
            start: 0x1000,
            length: 0x80,
            file_offset: 0,
            source: None,
            // Entries 4 and 6: 0x1004 + 2 * entry.
            bytes: [vec![0; 4], vec![4, 0, 6, 0], vec![0; 0x78]]
                .concat()
                .into(),
        }];
        let reach = descend(&program, 0x1000..0x1080, &linear, false, none).unwrap();
        assert_eq!(reach.extents[0], (0x1000, 0x1014));
        assert!(reach.data.contains_key(&0x1004));
        assert!(!reach.instructions.iter().any(|i| i.address == 0x1004));
    }

    #[test]
    fn descent_keeps_reachable_code_resumes_and_falls_back_to_linear() {
        use flow::Flow::*;
        let mut program = kirin_domain::program::sample();
        program.functions = vec![kirin_domain::program::Function {
            name: "start".into(),
            start: 0x1000,
            end: 0x1040,
            blocks: vec![],
            isa: None,
            noreturn: false,
            name_source: Default::default(),
        }]
        .into();
        let instruction = |address| Instruction {
            address,
            bytes: vec![0; 4].into(),
            mnemonic: "op".into(),
            operands: "".into(),
            target: None,
            reference_kind: ReferenceKind::Unknown,
            memory_references: Default::default(),
        };
        // A loop that skips one instruction and ends in a self-jump at 0x100c;
        // the rest of the extent is data a linear pass misreads.
        let flows = BTreeMap::from([
            (0x1000, Conditional(0x1008)),
            (0x1004, Call(0x2000)),
            (0x1008, Next),
            (0x100c, Jump(0x100c)),
            (0x1010, Indirect),
        ]);
        let linear = |flows: &BTreeMap<u64, flow::Flow>| -> Vec<_> {
            (0x1000..0x1040)
                .step_by(4)
                .map(|a| (instruction(a), flows.get(&a).cloned().unwrap_or(Next)))
                .collect()
        };
        let addresses = |reach: &Reach| {
            reach
                .instructions
                .iter()
                .map(|i| i.address)
                .collect::<Vec<_>>()
        };
        let none = |_, _: Option<&str>| -> Result<Option<Vec<_>>> { panic!("nothing to resume") };
        let reach = descend(&program, 0x1000..0x1040, &linear(&flows), false, none).unwrap();
        assert_eq!(addresses(&reach), [0x1000, 0x1004, 0x1008, 0x100c]);
        assert_eq!(reach.extents, [(0x1000, 0x1010)]);
        // A linear pass that stopped early resumes at the reachable address.
        let all = linear(&flows);
        let mut resumed = vec![];
        let reach = descend(&program, 0x1000..0x1040, &all[..2], false, |address, _| {
            resumed.push(address);
            Ok(Some(
                all.iter()
                    .filter(|(i, _)| i.address >= address)
                    .cloned()
                    .collect(),
            ))
        })
        .unwrap();
        assert_eq!(resumed, [0x1008]);
        assert_eq!(addresses(&reach), [0x1000, 0x1004, 0x1008, 0x100c]);
        // Unknown successors keep the linear extent.
        {
            let mut flows = flows.clone();
            flows.insert(0x1008, Indirect);
            let reach = descend(&program, 0x1000..0x1040, &linear(&flows), false, none).unwrap();
            assert_eq!(reach.instructions.len(), 16);
            assert!(reach.extents.is_empty());
        }
        // So does a jump into an instruction that cannot also be listed.
        let mut into = flows.clone();
        into.insert(0x100c, Jump(0x1002));
        let reach = descend(
            &program,
            0x1000..0x1040,
            &linear(&into),
            false,
            |address, _| Ok(Some(vec![(instruction(address), Stop)])),
        )
        .unwrap();
        assert!(reach.extents.is_empty());
        assert_eq!(reach.instructions.len(), 16);
        let reach = descend(&program, 0x1000..0x1040, &linear(&into), false, |_, _| {
            Ok(Some(vec![]))
        })
        .unwrap();
        assert!(reach.extents.is_empty() && !reach.notes.is_empty());
    }

    #[test]
    fn ranges_cannot_destroy_defined_data_or_split_existing_instructions() {
        let program = kirin_domain::program::sample();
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

/// Parsed engine output of decoding windows. Background jobs each begin
/// with nothing decoded, so a function decoded again (a recrawl, or a job
/// after the one that found it) would otherwise run the engine once more
/// for every window it reads; the output depends only on the engine, its
/// input file and the arguments. Windows of upcoming jobs are fetched ahead
/// in parallel (`DecodeSession::prefetch`) and wait here until a job reads
/// them; a window already being fetched is waited for, never run twice.
mod windows {
    use crate::Result;
    type Disassembly = std::sync::Arc<super::Window>;
    use std::{
        collections::VecDeque,
        ffi::{OsStr, OsString},
        path::{Path, PathBuf},
        sync::{
            Condvar, Mutex,
            atomic::{AtomicBool, Ordering},
        },
        time::{Duration, Instant, SystemTime},
    };

    /// The most decoded windows kept, by their size in memory: a 64 KiB
    /// window of x86-64 code holds about 4 MB, and many wait at once while
    /// their jobs are fetched ahead.
    const CAPACITY: usize = 384 << 20;
    /// Larger windows are handed to the job that reads them, not kept for
    /// another: they are fetched ahead, and read once.
    const KEPT: usize = 512 << 10;
    /// A window fetched ahead that no job read in this long was mispredicted.
    const UNREAD: Duration = Duration::from_secs(30);

    #[derive(Clone, PartialEq)]
    pub struct Key {
        executable: PathBuf,
        input: PathBuf,
        stamp: (u64, SystemTime),
        args: Vec<OsString>,
    }

    struct Entry {
        key: Key,
        size: usize,
        listing: Disassembly,
        stored: Instant,
    }

    #[derive(Default)]
    struct Cache {
        entries: VecDeque<Entry>,
        fetching: Vec<Key>,
    }

    static CACHE: Mutex<Cache> = Mutex::new(Cache {
        entries: VecDeque::new(),
        fetching: Vec::new(),
    });
    static FETCHED: Condvar = Condvar::new();
    /// Since `signals` last read them: analysis waited for an engine (a
    /// window still being fetched, or one it reached before the fetchers),
    /// and fetched windows waited for analysis (no room to fetch more).
    static ANALYSIS_WAITED: AtomicBool = AtomicBool::new(false);
    static WINDOWS_WAITED: AtomicBool = AtomicBool::new(false);

    /// Whether analysis waited for engines, and whether windows waited for
    /// analysis, since the last call.
    pub fn signals() -> (bool, bool) {
        (
            ANALYSIS_WAITED.swap(false, Ordering::Relaxed),
            WINDOWS_WAITED.swap(false, Ordering::Relaxed),
        )
    }

    /// The key for a run reading `input`, unless its file cannot be stamped.
    pub fn key(executable: &Path, input: &Path, args: &[&OsStr]) -> Option<Key> {
        let metadata = std::fs::metadata(input).ok()?;
        Some(Key {
            executable: executable.to_owned(),
            input: input.to_owned(),
            stamp: (metadata.len(), metadata.modified().ok()?),
            args: args.iter().map(|arg| (*arg).to_owned()).collect(),
        })
    }

    fn take(cache: &mut Cache, key: &Key) -> Option<Disassembly> {
        let index = cache.entries.iter().position(|entry| entry.key == *key)?;
        if cache.entries[index].size > KEPT {
            FETCHED.notify_all();
            let entry = cache.entries.remove(index)?;
            keep_plain(cache, key, &entry.listing);
            Some(entry.listing)
        } else {
            Some(cache.entries[index].listing.clone())
        }
    }

    /// The window's listing: kept, fetched by another caller (waited for),
    /// or run here. `run` returns the listing and the size of its output.
    pub fn fetch(
        key: Option<Key>,
        run: impl FnOnce() -> Result<(Disassembly, usize)>,
    ) -> Result<Disassembly> {
        let Some(key) = key else {
            return run().map(|(listing, _)| listing);
        };
        {
            let mut cache = CACHE.lock().unwrap();
            loop {
                if let Some(listing) = take(&mut cache, &key) {
                    return Ok(listing);
                }
                if !cache.fetching.contains(&key) {
                    break;
                }
                ANALYSIS_WAITED.store(true, Ordering::Relaxed);
                cache = FETCHED.wait(cache).unwrap();
            }
            cache.fetching.push(key.clone());
        }
        let result = run();
        let mut cache = CACHE.lock().unwrap();
        cache.fetching.retain(|fetching| *fetching != key);
        FETCHED.notify_all();
        let (listing, size) = result?;
        // Kept for a later job reading it again; large ones are not.
        if size <= KEPT {
            store(&mut cache, key, size, listing.clone());
        } else {
            keep_plain(&mut cache, &key, &listing);
        }
        Ok(listing)
    }

    /// A window too large to keep whole is still kept as the plain run
    /// it holds, without what it lifted past where that run stopped, when
    /// that is small: a later job reading it again (a recrawl) gets the
    /// same instructions, and runs the engine for resumes past the stop.
    fn keep_plain(cache: &mut Cache, key: &Key, listing: &Disassembly) {
        if let Some(plain) = listing.plain() {
            let size = plain.size();
            if size <= KEPT {
                store(cache, key.clone(), size, std::sync::Arc::new(plain));
            }
        }
    }

    /// Bytes of windows fetched ahead and not yet read.
    fn waiting(cache: &Cache) -> usize {
        cache
            .entries
            .iter()
            .filter(|entry| entry.size > KEPT)
            .map(|entry| entry.size)
            .sum()
    }

    fn store(cache: &mut Cache, key: Key, size: usize, listing: Disassembly) {
        cache.entries.retain(|entry| {
            entry.key != key && !(entry.size > KEPT && entry.stored.elapsed() > UNREAD)
        });
        cache.entries.push_back(Entry {
            key,
            size,
            listing,
            stored: Instant::now(),
        });
        let mut total: usize = cache.entries.iter().map(|entry| entry.size).sum();
        while total > CAPACITY {
            let Some(oldest) = cache.entries.pop_front() else {
                break;
            };
            total -= oldest.size;
        }
    }

    /// Drops windows fetched ahead that are no longer `predicted`: the jobs
    /// went otherwise, and they would hold the room others need.
    pub fn keep_predicted(predicted: &[Key]) {
        let mut cache = CACHE.lock().unwrap();
        cache
            .entries
            .retain(|entry| entry.size <= KEPT || predicted.contains(&entry.key));
        FETCHED.notify_all();
    }

    /// Fetches the window into the cache for a later `fetch`, unless it is
    /// kept or being fetched. Windows fetched ahead and not yet read fill at
    /// most half the cache: until jobs read some, this waits.
    pub fn prefetch(
        key: Key,
        cancel: &crate::Cancellation,
        run: impl FnOnce() -> Result<(Disassembly, usize)>,
    ) {
        {
            let mut cache = CACHE.lock().unwrap();
            while waiting(&cache) > CAPACITY / 2 && !cancel.is_cancelled() {
                WINDOWS_WAITED.store(true, Ordering::Relaxed);
                let now = Instant::now();
                cache
                    .entries
                    .retain(|entry| !(entry.size > KEPT && now - entry.stored > UNREAD));
                cache = FETCHED
                    .wait_timeout(cache, Duration::from_millis(200))
                    .unwrap()
                    .0;
            }
            if cache.fetching.contains(&key) {
                // The job got here first: the fetchers fell behind.
                ANALYSIS_WAITED.store(true, Ordering::Relaxed);
            }
            if cancel.is_cancelled()
                || cache.fetching.contains(&key)
                || cache.entries.iter().any(|e| e.key == key)
            {
                return;
            }
            cache.fetching.push(key.clone());
        }
        let result = run();
        let mut cache = CACHE.lock().unwrap();
        cache.fetching.retain(|fetching| *fetching != key);
        if let Ok((listing, size)) = result
            && size <= CAPACITY / 4
        {
            store(&mut cache, key, size, listing);
        }
        FETCHED.notify_all();
    }
}
