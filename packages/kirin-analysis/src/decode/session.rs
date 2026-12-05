//! A decoding session over one verified source, for background jobs, and
//! the threads that fetch the windows of upcoming jobs ahead of them.
use super::{
    Decoding, LARGEST_FUNCTION, free_seeds,
    window::{cache, lifts_past, run_window, window_args},
};
use crate::{
    Cancellation, Error, Kuna, Result,
    engine::{gate, process, wire},
};
use kirin_model::program::Program;
use std::{
    ffi::{OsStr, OsString},
    io::Write,
    ops::Range,
    path::Path,
    time::Duration,
};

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

/// A window to fetch ahead: its key, engine arguments, range, and the
/// facts its conversion reads.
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
        let engine = crate::engine::input::for_program(&self.source, program, cancel)?;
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
        let engine = crate::engine::input::for_program(&self.source, program, cancel)?;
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
            let isa = crate::decode::isa::seed(program, seeds, start);
            let name_source =
                crate::signatures::engine_name_source(&program.labels, start, &function.name);
            program.functions.push(kirin_model::program::Function {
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
        let (analysis_waited, windows_waited) = cache::signals();
        gate::adjust_background(analysis_waited, windows_waited);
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
        let Ok(engine) = crate::engine::input::decode_input(&self.source, program, cancel) else {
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
