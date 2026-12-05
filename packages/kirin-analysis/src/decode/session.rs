//! Provides the decoding session that background jobs use over a single verified source.
//!
//! The module also runs the threads that fetch the windows of upcoming jobs ahead of them.

use super::{
    Decoding, LARGEST_FUNCTION, free_seeds,
    window::{cache, lifts_past, run_window, window_args},
};
use crate::{
    Cancellation, Error, Kuna, Result,
    kuna::{gate, process, wire},
};
use kirin_core::program::Program;
use std::{
    ffi::{OsStr, OsString},
    io::Write,
    ops::Range,
    path::Path,
    time::Duration,
};

/// Engine session over a verified source file, used by bounded background jobs.
///
/// Hashing and the version check happen once per session instead of once per function.
/// Each query then re-checks the file stamp, so results for changed bytes are never
/// published.
pub struct DecodeSession {
    kuna: Kuna,
    source: std::path::PathBuf,

    /// Stamp under which the content was hashed.
    stamp: crate::source::Stamp,
    image: String,

    /// Windows to fetch ahead in order, and the number of threads fetching them.
    ahead: std::sync::Arc<Ahead>,
}

// Starts threads that fetch the queue in `ahead` until as many run as background engines
// may. Each thread calls this again after every window, so a count that grows, for example
// once the memory of a first engine is measured, takes effect at once. Workers stop under
// the queue lock, so a worker that found the queue empty has counted itself out before a
// new queue is set.
fn fetch_ahead(ahead: &std::sync::Arc<Ahead>, executable: &Path, cancel: &Cancellation) {
    use std::sync::atomic::Ordering;
    let spawn = {
        let queue = ahead.queue.lock().unwrap();
        let running = ahead.threads.load(Ordering::SeqCst);
        let spawn = gate::background_parallelism()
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
            gate::fetch_ahead_here();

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
                cache::prefetch(key, &cancel, || {
                    run_window(&executable, &args, &cancel, true, &facts, &window)
                });
                fetch_ahead(&ahead, &executable, &cancel);
            }
        });
    }
}

/// Window to fetch ahead, as its cache key, engine arguments, range and the facts its
/// conversion reads.
type Prefetch = (
    cache::Key,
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
    /// Opens a session over `source` after checking the engine version and the source hash.
    ///
    /// # Errors
    ///
    /// Returns an error if the engine version is unsupported or `source` no longer has the
    /// content hash of `program`.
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

    /// Reads the engine string inventory and adds it to `program` as string data.
    pub fn discover_strings(&self, program: &mut Program, cancel: &Cancellation) -> Result<()> {
        let engine = crate::kuna::input::for_program(&self.source, program, cancel)?;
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
        crate::load::container::add_strings(program, strings.strings)?;
        program.revision += 1;

        Ok(())
    }

    /// Runs discovery again with `seeds` as declared entries and adds the functions it finds.
    ///
    /// ARM code pointers in `seeds` keep their Thumb bit. Only functions that start in
    /// executable memory outside every known function are added, and `accept` further limits
    /// where a new function may start. Their extents come from discovery, bounded by the next
    /// function or free seed.
    ///
    /// Returns the starts of the added functions.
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
        let engine = crate::kuna::input::for_program(&self.source, program, cancel)?;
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

            // An ARM seed with the Thumb bit set names a Thumb function.
            let isa = crate::decode::isa::seed(program, seeds, start);
            let name_source =
                crate::signatures::engine_name_source(&program.labels, start, &function.name);
            program.functions.push(kirin_core::program::Function {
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

    /// Checks that `program` belongs to this session and that the source file is unchanged.
    pub fn verify(&self, program: &Program) -> Result<()> {
        if program.image != self.image {
            return Err(Error::Protocol("Different analysis image".into()));
        }
        self.unchanged()
    }

    /// Decodes the known function starting at `address` as a single job.
    ///
    /// # Errors
    ///
    /// Returns `Error::Unsupported` if the function is larger than `LARGEST_FUNCTION`.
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

    /// Decodes `range` linearly, without inferring function boundaries.
    ///
    /// # Errors
    ///
    /// Returns `Error::Unsupported` if `range` is larger than 64 KiB.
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

    /// Moves the background engine count based on what fetching saw since the last call.
    ///
    /// Runs once per batch.
    pub fn adjust_engines(&self) {
        let (analysis_waited, windows_waited) = cache::signals();
        gate::adjust_background(analysis_waited, windows_waited);
    }

    /// Decodes the adjacent known functions in `range` as a single job.
    ///
    /// Unlike `decode_range`, this follows control flow, so the function extents of a raw
    /// image may shrink to their reachable code.
    ///
    /// Returns the notes and the address at which the gap crawl of a raw image ran out of
    /// budget. The rest of that gap is left for another job.
    ///
    /// # Errors
    ///
    /// Returns `Error::Unsupported` if `range` is larger than `LARGEST_FUNCTION`, or larger
    /// than 64 KiB while holding several functions.
    pub fn decode_functions(
        &self,
        program: &mut Program,
        range: Range<u64>,
        cancel: &Cancellation,
    ) -> Result<(Vec<String>, Option<u64>)> {
        if program.image != self.image {
            return Err(Error::Protocol("Different analysis image".into()));
        }

        // A job of several functions stays within 64 KiB. A single function may be larger,
        // since generated or heavily inlined code such as Rust often exceeds 100 KiB. It is
        // read in one window, and the engine output is split the same way as for a
        // smaller window.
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

    /// Starts fetching the first engine window of each job in `jobs` and returns at once.
    ///
    /// Each window is the one that `decode_functions` or `decode_seed` would read. Windows
    /// are fetched in order, on as many threads as background engines may run at once. The
    /// list replaces the list from the previous call.
    ///
    /// Jobs read the windows from the window cache, or wait for a window still being
    /// fetched. A wrong prediction costs an engine run, never a different result.
    pub fn prefetch(&self, program: &Program, jobs: &[Range<u64>], cancel: &Cancellation) {
        if program.image != self.image || jobs.is_empty() {
            return;
        }
        let Ok(engine) = crate::kuna::input::decode_input(&self.source, program, cancel) else {
            return;
        };

        // Prefetch threads convert what they fetch and read these facts to do so.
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
                // Matches how `decode_range_mut` chooses the first window of a flow job.
                let window = if program.raw_image.is_some() {
                    job.start..job.end.min(job.start.saturating_add(16 * 1024))
                } else {
                    job.clone()
                };
                let isa = crate::decode::isa::at(program, job.start);
                let engine = engine.window(&window, cancel).ok()?;
                let args = window_args(
                    &engine,
                    program,
                    window.clone(),
                    isa.as_deref(),
                    lifts_past(program),
                );
                let borrowed: Vec<&OsStr> = args.iter().map(OsString::as_os_str).collect();
                let key = cache::key(&self.kuna.executable, &engine.path, &borrowed)?;
                Some((key, args, window, facts.clone()))
            })
            .collect();
        cache::keep_predicted(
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

    /// Decodes by control flow from `range.start`, a seed outside every function.
    ///
    /// Decoding stops at `range.end`. The code of the seed belongs to no function, but its
    /// calls still name functions, and the gap crawl of a raw image continues after it.
    ///
    /// Returns the notes and the address at which the gap crawl ran out of budget.
    ///
    /// # Errors
    ///
    /// Returns `Error::Unsupported` if `range` is larger than 64 KiB.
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
