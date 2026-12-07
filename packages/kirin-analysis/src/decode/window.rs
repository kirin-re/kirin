//! Decoding windows: one linear run of the engine over a range, its
//! arguments, its listing read in pieces when it prints too much, and the
//! cache where windows fetched ahead wait for the job that reads them.

use super::{convert::convert_instructions, flow};
use crate::{
    Cancellation, Error, Kuna, Result,
    kuna::{process, wire},
};
use kirin_core::program::{Instruction, MemoryReference, Program};
use std::{
    collections::BTreeSet,
    ffi::{OsStr, OsString},
    ops::Range,
    path::Path,
    time::Duration,
};

impl Kuna {
    /// Runs one linear decode from `range.start`, stopping where Kuna stops.
    pub(super) fn linear(
        &self,
        engine: &crate::kuna::input::Input,
        program: &Program,
        window: (Range<u64>, Option<&str>),
        cancel: &Cancellation,
        verified: bool,
        notes: &mut Vec<String>,
    ) -> Result<Vec<(Instruction, flow::Flow)>> {
        self.linear_window(engine, program, window, cancel, verified, notes, false)
            .map(|(decoded, _)| decoded)
    }

    /// Decodes linearly like `linear` and also returns the window it read.
    ///
    /// If `past` is true (flow decoding), the engine also lifts past the bytes where the
    /// decode stopped (see `Window::serve`).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn linear_window(
        &self,
        engine: &crate::kuna::input::Input,
        program: &Program,
        (requested, isa): (Range<u64>, Option<&str>),
        cancel: &Cancellation,
        verified: bool,
        notes: &mut Vec<String>,
        past: bool,
    ) -> Result<(Linear, std::sync::Arc<Window>)> {
        let range = format!("0x{:x}-0x{:x}", requested.start, requested.end);
        let mode = isa;
        let engine = &engine.window(&requested)?;
        let args = window_args(engine, program, requested.clone(), isa, past);
        let args: Vec<&OsStr> = args.iter().map(OsString::as_os_str).collect();
        let key = cache::key(&self.executable, &engine.path, &args);
        let window = cache::fetch(key, || {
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

//
// MARK: Windows
//
/// Instructions and flow operations produced by a linear decode.
type Linear = Vec<(Instruction, flow::Flow)>;

/// Returns the engine arguments for a linear decode of `range` in mode `isa`.
pub(super) fn window_args(
    engine: &crate::kuna::input::Input,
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
        "--context-commits".into(),
    ]
    .into_iter()
    .chain(engine.args().map(OsStr::to_owned))
    .chain(crate::decode::isa::decode_mode(program))
    .chain(crate::decode::isa::args(isa))
    .chain(past.then(|| "--past-undecodable".into()))
    .collect()
}

/// Returns `true` if flow decoding of `program` may reuse the part of a window lifted past
/// undecodable bytes (see `Window::serve`).
///
/// This is false on 32-bit ARM. A run there carries context from one instruction to the
/// next, such as the mode and the conditions of an IT block. A resume served from an
/// earlier window can therefore differ from a run that starts at the resume address.
pub(super) fn lifts_past(program: &Program) -> bool {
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
    /// Returns the listing that a plain linear run over `range` would print, if the engine
    /// output of this window holds it.
    ///
    /// The listing holds the instructions from `range.start`, one after another, up to the
    /// first of these:
    ///
    /// - A unit that does not lift.
    /// - An instruction that would cross `range.end`.
    /// - `range.end`.
    ///
    /// A run from elsewhere lifts each instruction exactly as one starting there. Flow that
    /// resumes past the point where the decode of the window stopped, such as MSVC jump
    /// tables in `.text` or a marker word, therefore needs no engine run of its own.
    ///
    /// Returns `None` if `range.start` is not where an instruction or skipped unit begins,
    /// or if the listing ends before the range does.
    pub(super) fn serve(&self, range: &Range<u64>) -> Option<Vec<wire::Instruction>> {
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

    // Returns the window as a plain run, without what it lifted past where that run
    // would have stopped.
    //
    // Returns `None` when it lifted nothing past that point.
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

    // Estimates how much memory the window holds.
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
pub(super) fn run_window(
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

// Runs one linear decode and returns its output.
//
// Dense code can print more than the runner keeps, since a 64 KiB window of QEMU's
// x86-64 code prints over 64 MB of p-code. A run that overflows is read again in
// halves, the second from where the first stopped at its end, which produces the same
// listing in two runs.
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

//
// MARK: Listings
//
/// Time limit for the first attempt at a background decoding window.
///
/// It keeps a stuck window from holding a job.
const BACKGROUND_TIME: Duration = Duration::from_secs(2);

/// Time limit for a decoding window run in the foreground.
const FOREGROUND_TIME: Duration = Duration::from_secs(120);

/// Shortest run, in bytes, that is split in halves after overflowing the output limit.
///
/// A shorter run that overflows fails.
const MIN_SPLIT: u64 = 1024;

/// Length of the consecutive runs that make up a longer window.
///
/// One run would print more than the output limit (x86-64 prints about 48 MB per 64 KiB)
/// and be read again in halves, each overflowing in turn.
const PIECE: u64 = 64 * 1024;

// Reads `range` as a run up to `middle` and one from where that stopped.
//
// The result is the listing a single run would give. A single run also stops at the first
// byte it cannot read.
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

// Returns the `args` of a linear decode (`window_args`) for `range` instead.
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

// Converts one linear decode from `requested.start` into instructions and flow, as far
// as the engine went.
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

/// Parses the output of a decode run.
///
/// Kuna keeps valid instructions in its JSON when the walk reaches an undecodable byte
/// or cuts through an instruction. Only that documented partial result is usable.
pub(crate) fn decode_listing(output: std::process::Output) -> Result<wire::Disassembly> {
    if output.status.success() {
        return Ok(serde_json::from_slice(&output.stdout)?);
    }
    if output.status.code() == Some(1)
        && let Ok(listing) = serde_json::from_slice::<wire::Disassembly>(&output.stdout)
        && listing.truncated
        && listing.error.is_some()
        && listing.stop_reason.as_deref() == Some("decode_error")
    {
        return Ok(listing);
    }
    process::checked_output(output)?;

    unreachable!("unsuccessful output is rejected")
}

//
// MARK: Cache
//
/// Parsed engine output of decoding windows. Background jobs each begin
/// with nothing decoded, so a function decoded again (a recrawl, or a job
/// after the one that found it) would otherwise run the engine once more
/// for every window it reads; the output depends only on the engine, its
/// input file and the arguments. Windows of upcoming jobs are fetched ahead
/// in parallel (`DecodeSession::prefetch`) and wait here until a job reads
/// them; a window already being fetched is waited for, never run twice.
pub(super) mod cache {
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

    /// Maximum size in memory of the decoded windows kept: a 64 KiB window of x86-64 code
    /// holds about 4 MB, and many wait at once while their jobs are fetched ahead.
    const CAPACITY: usize = 384 << 20;
    /// Larger windows are handed to the job that reads them, not kept for
    /// another: they are fetched ahead, and read once.
    const KEPT: usize = 512 << 10;
    /// A window fetched ahead that no job read in this long was mispredicted.
    const UNREAD: Duration = Duration::from_secs(30);

    /// Identity of a decode window kept for reuse.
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

    /// Returns whether analysis waited for engines and whether windows waited for
    /// analysis since the last call.
    pub fn signals() -> (bool, bool) {
        (
            ANALYSIS_WAITED.swap(false, Ordering::Relaxed),
            WINDOWS_WAITED.swap(false, Ordering::Relaxed),
        )
    }

    /// Returns the key for a run reading `input`, unless its file cannot be stamped.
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

    /// Returns the listing of the window for `key`.
    ///
    /// The listing comes from the cache, from another caller that is already fetching it, or
    /// from `run`, in that order. `run` returns the listing and the size of its output.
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

    // Keeps a window too large to hold whole as the plain run it contains, without
    // what it lifted past where that run stopped, when that part is small.
    //
    // A later job reading it again (a recrawl) then gets the same instructions and runs
    // the engine only for resumes past the stop.
    fn keep_plain(cache: &mut Cache, key: &Key, listing: &Disassembly) {
        if let Some(plain) = listing.plain() {
            let size = plain.size();
            if size <= KEPT {
                store(cache, key.clone(), size, std::sync::Arc::new(plain));
            }
        }
    }

    // Returns the bytes of windows fetched ahead and not yet read.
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

#[cfg(test)]
mod tests {
    use super::*;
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
}

#[cfg(all(test, unix))]
mod partial_listing_tests {
    use super::*;
    use std::os::unix::process::ExitStatusExt;

    fn output(code: i32, body: &[u8]) -> std::process::Output {
        std::process::Output {
            status: std::process::ExitStatus::from_raw(code << 8),
            stdout: body.to_vec(),
            stderr: b"decode stopped".to_vec(),
        }
    }

    #[test]
    fn decode_boundary_keeps_valid_instructions_and_reports_the_stop() {
        let body = br#"{
            "instructions": [{"address": 4096, "size": 1, "bytes": "90",
                "mnemonic": "NOP", "operands": "", "ops": []}],
            "truncated": true, "notes": [], "stop_reason": "decode_error",
            "error": {"address": 4097, "message": "instruction crosses the requested or mapped boundary"}
        }"#;
        let listing = decode_listing(output(1, body)).unwrap();
        assert_eq!(listing.instructions.len(), 1);
        assert_eq!(listing.instructions[0].address, 4096);
        assert_eq!(listing.error.unwrap().address, 4097);
        assert!(decode_listing(output(2, body)).is_err());
    }

    #[test]
    fn process_errors_are_not_mistaken_for_partial_analysis() {
        assert!(decode_listing(output(1, b"not JSON")).is_err());
        assert!(
            decode_listing(output(
                1,
                br#"{
            "instructions": [], "truncated": false, "notes": [],
            "stop_reason": "complete", "error": null
        }"#
            ))
            .is_err()
        );
    }
}
