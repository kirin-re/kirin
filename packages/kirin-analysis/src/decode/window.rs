//! Decoding windows: one linear lift of a range on a decode server, converted to
//! instructions, and the cache where windows fetched ahead wait for the job that reads them.

use super::{
    convert::convert_instructions,
    flow,
    pcode::{self, Listing},
};
use crate::{
    Cancellation, Engine, Error, Result,
    engine::{process, server},
};
use kirin_core::program::{Instruction, MemoryReference, Program};
use kirin_engine_protocol::{Answer, Input, Lift, Purpose, Request};
use std::{collections::BTreeSet, ops::Range, time::Duration};

impl Engine {
    /// Returns the decode server that reads the code of `program` through `input` in mode
    /// `isa`.
    pub(crate) fn decoder(
        &self,
        program: &Program,
        input: &Input,
        isa: Option<&str>,
    ) -> server::Key {
        let mut input = input.clone();
        super::isa::decode_load(program, &mut input);
        if let Some(isa) = isa {
            input.isa = Some(isa.to_owned());
        }
        server::Key {
            image: program.image.clone(),
            executable: self.executable.clone(),
            input,
            purpose: Purpose::Decode,
        }
    }

    /// Runs one linear decode from `range.start` on `decoder`, stopping where the engine
    /// stops.
    pub(super) fn linear(
        &self,
        decoder: &server::Key,
        program: &Program,
        range: Range<u64>,
        cancel: &Cancellation,
        verified: bool,
        notes: &mut Vec<String>,
    ) -> Result<Linear> {
        self.linear_window(decoder, program, range, cancel, verified, notes, false)
            .map(|(decoded, _)| decoded)
    }

    /// Decodes linearly like `linear` and also returns the window it read.
    ///
    /// If `past` is true (flow decoding), the engine also lifts past the bytes where the
    /// decode stopped (see `Window::serve`).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn linear_window(
        &self,
        decoder: &server::Key,
        program: &Program,
        requested: Range<u64>,
        cancel: &Cancellation,
        verified: bool,
        notes: &mut Vec<String>,
        past: bool,
    ) -> Result<(Linear, std::sync::Arc<Window>)> {
        let range = format!("0x{:x}-0x{:x}", requested.start, requested.end);
        let key = cache::key(decoder, &requested, past);
        let window = cache::fetch(key, || {
            run_window(decoder, cancel, verified, program, &requested, past)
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
        Ok((self.unbundle(decoder, program, decoded, cancel)?, window))
    }
}

//
// MARK: Windows
//
/// Instructions and flow operations produced by a linear decode.
type Linear = Vec<(Instruction, flow::Flow)>;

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

    /// When lifting past undecodable units: what the engine lifted after the first unit
    /// that did not lift, and the units that did not lift. `decoded` ends where a plain
    /// run would have stopped.
    beyond: Vec<pcode::Instruction>,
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
    pub(super) fn serve(&self, range: &Range<u64>) -> Option<Vec<pcode::Instruction>> {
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
                std::mem::size_of::<pcode::Instruction>()
                    + instruction.bytes.len()
                    + instruction.mnemonic.len()
                    + instruction.operands.len()
                    + instruction
                        .ops
                        .iter()
                        .map(|op| {
                            std::mem::size_of::<pcode::Op>()
                                + op.inputs.len() * std::mem::size_of::<pcode::Varnode>()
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

/// Lifts a decoding window and converts it for `program` (or its facts).
///
/// Once the session verified its input (`verified`), this is background work, bounded to
/// two seconds before it runs again with the foreground limit. Returns the window and its
/// size in memory.
pub(super) fn run_window(
    decoder: &server::Key,
    cancel: &Cancellation,
    verified: bool,
    program: &Program,
    requested: &Range<u64>,
    past: bool,
) -> Result<(std::sync::Arc<Window>, usize)> {
    let listing = lift(decoder, requested.clone(), past, cancel, verified)?;
    let window = convert_window(listing, program, requested.clone());
    let size = window.size();
    Ok((std::sync::Arc::new(window), size))
}

/// Time limit for the first attempt at a background decoding window.
///
/// It keeps a stuck window from holding a job.
const BACKGROUND_TIME: Duration = Duration::from_secs(2);

/// Time limit for a decoding window lifted in the foreground.
const FOREGROUND_TIME: Duration = Duration::from_secs(120);

/// Lifts `range` linearly on the decode server for `decoder`.
///
/// If `past` is true, the engine notes and skips each unit that does not lift and goes on
/// to the end of the range. If `background` is true, the lift waits for a background engine
/// slot.
///
/// # Errors
///
/// Returns the engine failure, such as a range that does not start in mapped memory.
pub(crate) fn lift(
    decoder: &server::Key,
    range: Range<u64>,
    past: bool,
    cancel: &Cancellation,
    background: bool,
) -> Result<Listing> {
    let length = range.end - range.start;
    let request = Request::Lift(Lift {
        window: kirin_engine_protocol::Window {
            start: range.start,
            count: Some(u32::try_from(length).unwrap_or(u32::MAX)),
            bytes: Some(length),
        },
        past_undecodable: past,
    });
    let ask = |timeout| server::ask(decoder, request.clone(), cancel, timeout, background);
    let answer = match ask(if background {
        BACKGROUND_TIME
    } else {
        FOREGROUND_TIME
    }) {
        // A background engine runs niced beside others and the user's decompiles, so a
        // window that takes half a second alone can pass its limit on a busy machine.
        // Running out of time says nothing about the bytes: the window runs again with the
        // foreground limit, so what decodes never depends on timing.
        Err(Error::Engine(message)) if background && message == process::TIMED_OUT => {
            ask(FOREGROUND_TIME)
        }
        answer => answer,
    }?;
    let (Answer::Lifted(lifted), _) = answer else {
        return Err(crate::engine::unexpected());
    };
    Listing::of(lifted)
}

// Converts one linear decode from `requested.start` into instructions and flow, as far
// as the engine went.
fn convert_window(mut listing: Listing, program: &Program, requested: Range<u64>) -> Window {
    // A run past undecodable units reads as the plain run up to the first
    // of them (stopped there, truncated), plus what lies beyond it.
    let beyond = match listing.skipped.first() {
        Some(first) => {
            let at = listing
                .instructions
                .partition_point(|i| i.address < first.0);
            listing.error = Some(first.clone());
            listing.truncated = true;
            listing.instructions.split_off(at)
        }
        None => Vec::new(),
    };
    let mut window = Window {
        notes: listing.notes,
        error: listing.error,
        truncated: listing.truncated,
        decoded: Ok(Vec::new()),
        beyond,
        skipped: listing
            .skipped
            .into_iter()
            .map(|(address, _)| address)
            .collect(),
    };
    window.decoded = convert_instructions(listing.instructions, program, requested).map_err(
        |error| match error {
            Error::Protocol(message) => message,
            other => other.to_string(),
        },
    );

    window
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
    use crate::{Result, engine::server};
    type Disassembly = std::sync::Arc<super::Window>;
    use std::{
        collections::VecDeque,
        ops::Range,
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
        decoder: server::Key,
        stamp: (u64, SystemTime),
        range: Range<u64>,
        past: bool,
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

    /// Returns the key for lifting `range` on `decoder`, unless its file cannot be stamped.
    pub fn key(decoder: &server::Key, range: &Range<u64>, past: bool) -> Option<Key> {
        let metadata = std::fs::metadata(&decoder.input.file).ok()?;
        Some(Key {
            decoder: decoder.clone(),
            stamp: (metadata.len(), metadata.modified().ok()?),
            range: range.clone(),
            past,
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
