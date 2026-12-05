//! Background analysis worker that decodes a program incrementally in batches.
//!
//! Each batch starts from the published baseline, decodes queued functions, runs the
//! whole-program passes, and returns a new `ProgramView` for the caller to publish.

use super::automatic_target;
use crate::{knowledge::ClassifiedRange, program_view::ProgramView};
use kirin_core::program::Program;
use std::{
    collections::BTreeSet,
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
#[derive(Default)]
struct Queue {
    initialized: bool,
    excluded: BTreeSet<u64>,
    ranges: Vec<ClassifiedRange>,

    /// If true, analysis is paused because it reached its memory allowance.
    budget_pause: bool,

    /// Memory use when the user last resumed past the allowance.
    ///
    /// Analysis continues from this point for one more step before it pauses again.
    resumed: Option<kirin_analysis::Memory>,
    pending: BTreeSet<u64>,
    attempted: BTreeSet<u64>,
    priority: Option<u64>,
    priority_streak: usize,
    total: usize,
    failed: BTreeSet<u64>,
    in_flight: BTreeSet<u64>,

    /// Code pointers already passed to function discovery, so each is tried only once.
    seeded: BTreeSet<u64>,

    /// Starts of raw-image gaps that a job already crawled, so each gap is read only once.
    ///
    /// A crawl that stops partway leaves a gap with a new start.
    crawled: BTreeSet<u64>,

    /// Decoded functions queued again so that a crawl continues past their end.
    recrawl: BTreeSet<u64>,

    /// If true, the project has seeds that the baseline has not grown from yet.
    unseeded: bool,

    /// If true, user-created functions are waiting for signature matching.
    unmatched: bool,
    paused: bool,
    stopped: bool,
}

/// Initial job queue, built without holding the queue lock.
///
/// Checking coverage can walk millions of instructions.
struct InitialQueue {
    all: BTreeSet<u64>,
    eligible: BTreeSet<u64>,
    excluded: BTreeSet<u64>,
    attempted: BTreeSet<u64>,
}

impl InitialQueue {
    fn new(program: &Program, ranges: &[ClassifiedRange]) -> Self {
        let all: BTreeSet<_> = program
            .functions
            .iter()
            .filter(|function| !super::function_complete(program, function))
            .map(|function| function.start)
            .chain(
                program
                    .seeds
                    .keys()
                    .copied()
                    .filter(|seed| super::undecoded_seed(program, *seed)),
            )
            .collect();
        let (excluded, eligible): (BTreeSet<_>, BTreeSet<_>) = all
            .iter()
            .copied()
            .partition(|address| super::start_excluded(*address, ranges));

        Self {
            all,
            eligible,
            attempted: excluded.clone(),
            excluded,
        }
    }
}

/// Handle to a background decoding session.
///
/// Clones share the job queue, the decode session, and the cancellation token.
#[derive(Clone, Default)]
pub struct BackgroundAnalysis {
    queue: Arc<Mutex<Queue>>,
    session: Arc<Mutex<Option<kirin_analysis::DecodeSession>>>,
    cancel: kirin_analysis::Cancellation,

    /// Start time and duration of the last data inference run.
    ///
    /// Inference rescans every instruction reference, so its frequency is bounded by its cost.
    inferred: Arc<Mutex<Option<(Instant, Duration)>>>,

    /// Time the last batch spent outside decoding.
    ///
    /// This covers cloning the program, the whole-program passes, and building the snapshot.
    /// Batches decode for longer when this overhead is large.
    overhead: Arc<Mutex<Duration>>,
}

/// Progress counters of background decoding, shown in the status bar.
#[derive(Clone, Copy, Default)]
pub struct Progress {
    /// Number of queued addresses that were attempted and are no longer in flight.
    pub completed: usize,

    /// Number of addresses queued since the session started.
    pub total: usize,
    pub failed: usize,
    pub paused: bool,

    /// If true, the pause came from reaching the memory allowance.
    pub budget_paused: bool,

    /// If true, the caller stopped analysis after an error.
    ///
    /// Retrying a function or adding seeds or created functions clears it.
    pub stopped: bool,
}

/// Result of a single decoding batch, ready for the caller to publish.
pub struct Batch {
    pub view: ProgramView,

    /// Diagnostics to show the user.
    pub notes: Vec<String>,

    /// Addresses this batch finished, which `BackgroundAnalysis::reject` requeues.
    pub attempted: Vec<u64>,

    /// If true, the batch changed the program relative to the baseline.
    pub changed: bool,

    /// Seconds spent building `view`.
    pub snapshot_seconds: f64,
}

impl BackgroundAnalysis {
    /// Returns `true` if `other` is a clone of this handle and shares its queue.
    pub fn same_session(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.queue, &other.queue)
    }

    /// Cancels the session, including engine work in progress.
    pub fn cancel(&self) {
        self.cancel.cancel();
    }

    /// Returns `true` if the session was cancelled.
    pub fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }

    /// Sets the job to run next, usually the function the user is viewing.
    ///
    /// After eight consecutive priority jobs, the next job comes from queue order instead,

    /// so the rest of the queue keeps moving.
    pub fn prioritize(&self, address: Option<u64>) {
        self.queue.lock().unwrap().priority = address;
    }

    /// Pauses or resumes analysis.
    ///
    /// Resuming from a memory-allowance pause records the current memory use, so
    /// analysis continues for one more step past the allowance.
    pub fn toggle_pause(&self) {
        let mut q = self.queue.lock().unwrap();
        if q.budget_pause {
            q.resumed = Some(kirin_analysis::memory_now());
            q.budget_pause = false;
        }
        q.paused = !q.paused;
    }

    /// Returns the current progress counters.
    pub fn progress(&self) -> Progress {
        let q = self.queue.lock().unwrap();
        Progress {
            completed: q.attempted.len() - q.in_flight.len(),
            total: q.total,
            failed: q.failed.len(),
            paused: q.paused,
            budget_paused: q.budget_pause,
            stopped: q.stopped,
        }
    }

    /// Returns `true` if background decoding has tried `function` and is not decoding it now.
    ///
    /// The context menu uses this to offer Retry function decoding.
    pub fn attempted(&self, function: u64) -> bool {
        let q = self.queue.lock().unwrap();
        q.attempted.contains(&function) && !q.in_flight.contains(&function)
    }

    /// Queues `function` for decoding again and makes it the next job.
    pub fn retry(&self, function: u64) {
        let mut q = self.queue.lock().unwrap();
        q.attempted.remove(&function);
        q.failed.remove(&function);
        q.pending.insert(function);
        q.priority = Some(function);
        q.stopped = false;
    }

    /// Requeues every address that a discarded `batch` attempted.
    ///
    /// The caller rejects a batch whose baseline or knowledge changed while it ran.
    pub fn reject(&self, batch: &Batch) {
        let mut q = self.queue.lock().unwrap();

        for function in &batch.attempted {
            q.attempted.remove(function);
            q.failed.remove(function);
            q.excluded.remove(function);
            q.pending.insert(*function);
        }
    }

    /// Updates the classified ranges that exclude addresses from automatic decoding.
    ///
    /// When `ranges` differ from the current ones, every excluded address is queued again
    /// so the next batch rechecks it.
    pub fn reconcile_assertions(&self, ranges: &[ClassifiedRange]) {
        let mut q = self.queue.lock().unwrap();
        if q.ranges != ranges {
            let excluded = std::mem::take(&mut q.excluded);

            for address in excluded {
                q.attempted.remove(&address);
                q.pending.insert(address);
            }
            q.ranges = ranges.to_vec();
        }
    }

    /// Records whether the project has seeds that the baseline lacks.
    ///
    /// New seeds wake an idle analysis so that it grows the program from them.
    pub fn reconcile_seeds(&self, unseeded: bool) {
        let mut q = self.queue.lock().unwrap();
        if unseeded && !q.unseeded {
            q.stopped = false;
        }
        q.unseeded = unseeded;
    }

    /// Records whether user-created functions still need signature matching.
    ///
    /// See `open::identification_owed`.
    /// Unmatched functions wake an idle analysis so that it matches them.
    pub fn reconcile_unmatched(&self, unmatched: bool) {
        let mut q = self.queue.lock().unwrap();
        if unmatched && !q.unmatched {
            q.stopped = false;
        }
        q.unmatched = unmatched;
    }

    // Keeps the last published snapshot and requeues the unpublished batch for after resume.
    fn pause_for_allocation(&self, completed: &[u64], current: &[u64]) {
        let mut q = self.queue.lock().unwrap();

        for address in completed.iter().chain(current) {
            q.attempted.remove(address);
            q.failed.remove(address);
            q.in_flight.remove(address);
            q.pending.insert(*address);
        }
        q.paused = true;
        q.budget_pause = true;
    }

    /// Stops analysis until new work wakes it.
    pub fn stop(&self) {
        self.queue.lock().unwrap().stopped = true;
    }

    /// Returns `true` if the queue is initialized and has no work left, or analysis is stopped.
    pub fn idle(&self) -> bool {
        let q = self.queue.lock().unwrap();
        q.initialized
            && ((q.pending.is_empty() && q.in_flight.is_empty() && !q.unseeded && !q.unmatched)
                || q.stopped)
    }

    /// Predicts the ranges of the next `count` jobs, as `take` and `job_range` would choose
    /// them from `program` now.
    ///
    /// Later jobs see what earlier jobs decoded, so some predictions may be wrong.
    /// A wrong prediction costs only the window fetched for it.
    fn upcoming(
        &self,
        program: &kirin_core::program::Program,
        ranges: &[crate::knowledge::ClassifiedRange],
        count: usize,
    ) -> Vec<std::ops::Range<u64>> {
        // Prefetch is advisory. Bound the lookahead and release the queue
        // before checking instruction coverage or planning decode windows.
        let candidates: Vec<_> = {
            let q = self.queue.lock().unwrap();
            if q.paused || q.stopped {
                return vec![];
            }
            let priority = q
                .priority
                .filter(|p| q.pending.contains(p) && q.priority_streak < 8);
            priority
                .into_iter()
                .chain(q.pending.iter().copied())
                .take(count.saturating_mul(16))
                .map(|address| (address, q.recrawl.contains(&address)))
                .collect()
        };
        let mut claimed = std::collections::BTreeSet::new();
        let mut crawled = std::collections::BTreeSet::new();
        let mut jobs = Vec::new();

        for (function, recrawl) in candidates {
            if jobs.len() >= count {
                break;
            }
            if !claimed.insert(function) {
                continue;
            }
            let seed = program
                .functions
                .binary_search_by_key(&function, |f| f.start)
                .is_err();
            let skipped = if seed {
                super::start_excluded(function, ranges) || !super::undecoded_seed(program, function)
            } else {
                !recrawl && automatic_target(program, function, ranges).is_err()
            };
            if skipped {
                continue;
            }
            let (job, _) = job_range(
                program,
                ranges,
                function,
                seed,
                |start| {
                    self.queue.lock().unwrap().pending.contains(&start) && claimed.insert(start)
                },
                |end| !self.queue.lock().unwrap().crawled.contains(&end) && crawled.insert(end),
            );
            jobs.push(job);
        }
        jobs
    }

    fn install_initial(&self, initial: InitialQueue, ranges: &[ClassifiedRange]) {
        let mut q = self.queue.lock().unwrap();
        if q.initialized {
            return;
        }

        q.total = initial.all.len();

        // An annotation edit may arrive while coverage is being checked.
        // Never publish exclusions computed for the superseded ranges.
        let mut pending = if q.ranges == ranges {
            q.excluded = initial.excluded;
            q.attempted = initial.attempted;
            initial.eligible
        } else {
            initial.all
        };

        for address in std::mem::take(&mut q.pending) {
            pending.insert(address);
        }

        q.pending = pending;
        q.initialized = true;
    }

    /// Claims the next job, returning its address and whether it is the prioritized job.
    fn take(&self) -> Option<(u64, bool)> {
        let mut q = self.queue.lock().unwrap();
        if q.paused || q.stopped {
            return None;
        }
        let priority = q
            .priority
            .filter(|p| q.pending.contains(p) && q.priority_streak < 8);
        let next = priority.or_else(|| q.pending.first().copied())?;
        if priority.is_some() {
            q.priority_streak += 1;
        } else {
            q.priority_streak = 0;
        }
        q.pending.remove(&next);
        q.attempted.insert(next);
        q.in_flight.insert(next);
        Some((next, priority.is_some()))
    }

    /// Decodes the next batch of jobs on top of `baseline` and returns the resulting snapshot.
    ///
    /// A batch runs at most sixteen jobs and decodes for 250 ms to 2 s.
    /// Programs with slow whole-program passes get the longer budgets.
    ///
    /// `seeds` and `created` come from the project.
    /// Seeds that the baseline has not grown from become function starts before any job runs.
    /// The caller must rebuild a baseline that was grown from a seed the project removed.
    ///
    /// # Errors
    ///
    /// Returns an error if the decode session cannot start or no longer matches `baseline`,

    /// if analysis is cancelled, if an engine runs out of memory (which also pauses
    /// analysis), or if signature matching fails.
    pub fn run_batch(
        &self,
        source: &Path,
        baseline: &Program,
        ranges: &[ClassifiedRange],
        seeds: &std::collections::BTreeMap<u64, Option<String>>,
        created: &std::collections::BTreeSet<u64>,
    ) -> Result<Batch, String> {
        self.reconcile_assertions(ranges);
        if !self.queue.lock().unwrap().initialized {
            self.install_initial(InitialQueue::new(baseline, ranges), ranges);
        }
        let batch_started = Instant::now();
        let mut program = baseline.clone();
        let cloned = batch_started.elapsed();
        let mut attempted = Vec::new();
        let mut notes = Vec::new();
        if program.seeds != *seeds {
            // Each seed bounds the code of the other seeds, so all seeds are added before
            // any job is chosen.
            let added: Vec<_> = seeds
                .iter()
                .filter(|(address, isa)| program.seeds.get(address) != Some(isa))
                .map(|(address, isa)| (*address, isa.clone()))
                .collect();
            program.seeds = seeds.clone();
            let mut queued = Vec::new();

            for (address, isa) in added {
                queued.extend(super::seed_job(&mut program, address, isa.as_deref()));
            }
            program.revision += 1;
            let mut q = self.queue.lock().unwrap();
            q.total += queued.len();
            q.priority = queued.first().copied().or(q.priority);
            q.priority_streak = 0;
            q.stopped = false;

            for address in queued {
                if !q.excluded.contains(&address) {
                    q.attempted.remove(&address);
                    q.failed.remove(&address);
                    q.pending.insert(address);
                }
            }
            q.unseeded = false;
        }
        let memory = kirin_analysis::memory_now();
        {
            let mut q = self.queue.lock().unwrap();
            if !q.pending.is_empty() && !q.paused && over_allowance(allowance(), memory, q.resumed)
            {
                q.paused = true;
                q.budget_pause = true;
                let gib = |bytes: Option<u64>| {
                    bytes.map_or("?".into(), |bytes| {
                        format!("{:.1}", bytes as f64 / (1u64 << 30) as f64)
                    })
                };
                notes.push(format!(
                    "Automatic analysis paused to keep memory free: Kirin holds {} GiB and \
                         {} GiB of memory is available. Resume from the status bar to go on, \
                         or change Analysis memory in Preferences → Analysis.",
                    gib(memory.resident),
                    gib(memory.available)
                ));
            }
        }
        let mut session = self.session.lock().unwrap();
        let initializing = session.is_none();
        if session.is_none() {
            *session = Some(
                kirin_analysis::DecodeSession::new(source, baseline, &self.cancel)
                    .map_err(|e| e.to_string())?,
            );
        }
        if let Some(session) = session.as_ref() {
            session.verify(baseline).map_err(|e| e.to_string())?;
        }

        // Strings come from analysis, so a program that was only loaded has none yet.
        if initializing
            && program.analysis.is_some()
            && program.evidence.strings.is_empty()
            && let Err(error) = session
                .as_ref()
                .unwrap()
                .discover_strings(&mut program, &self.cancel)
        {
            notes.push(format!("Strings unavailable: {error}"));
        }

        // The engine reads the windows of upcoming jobs in parallel while this batch
        // works through them in order.
        let session_ref = session.as_ref().unwrap();
        session_ref.adjust_engines();
        let upcoming = self.upcoming(&program, ranges, 32);
        session_ref.prefetch(&program, &upcoming, &self.cancel);
        let started = Instant::now();

        // Each batch ends with whole-program work: call targets, inference, and the
        // published snapshot. On a large program this takes most of a second.
        // Decoding runs four times as long as that overhead, clamped to 250 ms to 2 s,
        // so the overhead stays near a fifth of the batch.
        let budget = (*self.overhead.lock().unwrap() * 4)
            .clamp(Duration::from_millis(250), Duration::from_secs(2));
        // Set when a job cleared data items. Inference must rebuild them even if
        // decoding changed nothing.
        let mut cleared = false;
        let mut urgent = false;

        // Counts jobs, not functions. A job decodes a group of adjacent functions in a
        // single engine run.
        let mut jobs = 0;

        while !self.cancel.is_cancelled() && !urgent && jobs < 16 && started.elapsed() < budget {
            jobs += 1;
            let Some((function, priority)) = self.take() else {
                break;
            };

            // The function the user is viewing is published as soon as it is decoded.
            urgent = priority;

            // A job is either a function start or a seed outside every function.
            // A seed that analysis has since made a function or reached is skipped.
            let seed = program
                .functions
                .binary_search_by_key(&function, |f| f.start)
                .is_err();
            if seed {
                let excluded = super::start_excluded(function, ranges);
                if excluded || !super::undecoded_seed(&program, function) {
                    attempted.push(function);
                    let mut q = self.queue.lock().unwrap();
                    q.in_flight.remove(&function);
                    if excluded {
                        q.excluded.insert(function);
                    }
                    continue;
                }
            }
            let recrawl = self.queue.lock().unwrap().recrawl.remove(&function);
            if !seed && !recrawl && automatic_target(&program, function, ranges).is_err() {
                attempted.push(function);
                let mut q = self.queue.lock().unwrap();
                q.in_flight.remove(&function);
                q.excluded.insert(function);
                continue;
            }
            let (job, group) = job_range(
                &program,
                ranges,
                function,
                seed,
                |start| {
                    let mut q = self.queue.lock().unwrap();
                    if !q.pending.remove(&start) {
                        return false;
                    }
                    q.attempted.insert(start);
                    q.in_flight.insert(start);
                    true
                },
                |end| self.queue.lock().unwrap().crawled.insert(end),
            );
            let end = job.end;

            // All data in this baseline is derived, and user data is layered over it later.
            // Automatic items therefore yield to code, and inference below rebuilds
            // whatever the decoded instructions leave free.
            // Data items are sorted and do not overlap, so only the last item starting
            // before `end` can reach into the job.
            let overlapping = program.data[..program.data.partition_point(|d| d.address < end)]
                .last()
                .is_some_and(|d| d.address + d.bytes.len() as u64 > function);
            if overlapping {
                cleared = true;
                program
                    .data
                    .retain(|d| d.address >= end || d.address + d.bytes.len() as u64 <= function);
            }
            let session = session.as_ref().unwrap();
            let result = if seed {
                session.decode_seed(&mut program, function..end, &self.cancel)
            } else {
                session.decode_functions(&mut program, function..end, &self.cancel)
            };
            if let Err(kirin_analysis::Error::Io(error)) = &result
                && error.kind() == std::io::ErrorKind::OutOfMemory
            {
                self.pause_for_allocation(&attempted, &group);
                return Err(format!("Automatic analysis paused: {error}"));
            }
            let successful = result.is_ok();

            // A crawl that ran out of budget leaves the rest of its gap undecoded.
            // The function before the stop is queued again so the crawl continues from
            // there. Each gap start is still crawled only once.
            let result = result.map(|(notes, stop)| {
                if let Some(stop) = stop
                    && let Some(before) = program.functions.iter().rev().find(|f| f.end <= stop)
                {
                    let mut q = self.queue.lock().unwrap();
                    if !q.crawled.contains(&before.end) && !q.excluded.contains(&before.start) {
                        q.attempted.remove(&before.start);
                        q.recrawl.insert(before.start);
                        q.pending.insert(before.start);
                    }
                }
                notes
            });

            match result {
                Ok(diagnostics) => notes.extend(diagnostics),
                Err(error) => notes.push(format!("Automatic decoding at 0x{function:x}: {error}")),
            }

            // A failure on the first function of a job counts as a failed attempt.
            // Later group members that the job did not complete are queued again on
            // their own.
            for (index, address) in group.into_iter().enumerate() {
                self.queue.lock().unwrap().in_flight.remove(&address);
                let complete = if seed {
                    !super::undecoded_seed(&program, address)
                } else {
                    program
                        .functions
                        .get(program.functions.partition_point(|f| f.start < address))
                        .is_some_and(|f| super::function_complete(&program, f))
                };
                if successful && complete {
                    attempted.push(address);
                } else if index == 0 {
                    attempted.push(address);
                    self.queue.lock().unwrap().failed.insert(address);
                } else {
                    let mut q = self.queue.lock().unwrap();
                    q.attempted.remove(&address);
                    q.pending.insert(address);
                }
            }
        }
        if self.cancel.is_cancelled() {
            return Err("Analysis cancelled".into());
        }
        if let Some(session) = session.as_ref() {
            session.verify(baseline).map_err(|e| e.to_string())?;
        }
        let decoded = Instant::now();
        let changed = program.revision != baseline.revision || cleared;
        if changed {
            let calls = super::call_targets(&mut program);
            let remoded = super::pointer_modes(&mut program);
            if !remoded.is_empty() {
                program.revision += 1;
            }
            let grown = super::absorb_branch_targets(&mut program);
            {
                let mut q = self.queue.lock().unwrap();
                q.total += calls.added.len();

                for address in calls
                    .added
                    .into_iter()
                    .chain(calls.changed)
                    .chain(remoded)
                    .chain(grown)
                {
                    if !q.excluded.contains(&address) {
                        q.attempted.remove(&address);
                        q.failed.remove(&address);
                        q.pending.insert(address);
                    }
                }
            }
            let finished = self.queue.lock().unwrap().pending.is_empty();
            let mut inferred = self.inferred.lock().unwrap();

            // Inference reads the whole program, which takes most of a second on a large
            // program. It runs at most every 2 s and never more than an eighth of the time.
            // A program that was only loaded gets no data analysis, although code the
            // user disassembles there still decodes.
            if program.analysis.is_some()
                && (initializing
                    || finished
                    || inferred.is_none_or(|(at, took)| {
                        at.elapsed() >= Duration::from_secs(2).max(took * 8)
                    }))
            {
                let started = Instant::now();
                crate::analysis::data::infer(&mut program);
                *inferred = Some((Instant::now(), started.elapsed()));

                // Pointers typed by inference may determine the ISA mode of functions.
                let remoded = super::pointer_modes(&mut program);
                if !remoded.is_empty() {
                    program.revision += 1;
                    let mut q = self.queue.lock().unwrap();

                    for address in remoded {
                        if !q.excluded.contains(&address) {
                            q.attempted.remove(&address);
                            q.failed.remove(&address);
                            q.pending.insert(address);
                        }
                    }
                }
            }

            // Once known functions are decoded and their extents are settled, code
            // pointers in data reveal functions that no call reaches.
            if finished && let Some(session) = session.as_ref() {
                let candidates = super::pointer_seeds(&program);
                let seeds: Vec<_> = {
                    let mut q = self.queue.lock().unwrap();
                    candidates
                        .into_iter()
                        .filter(|seed| q.seeded.insert(*seed))
                        .collect()
                };
                let span = program.clone();
                let accept = |address: u64| super::code_span(&span, address);

                match session.discover_functions(&mut program, &seeds, &accept, &self.cancel) {
                    Ok(added) if !added.is_empty() => {
                        let mut q = self.queue.lock().unwrap();
                        q.total += added.len();
                        q.pending.extend(added);
                    }
                    Ok(_) => {}
                    Err(kirin_analysis::Error::Cancelled) => {
                        return Err("Analysis cancelled".into());
                    }
                    Err(error) => {
                        notes.push(format!("Function discovery from code pointers: {error}"))
                    }
                }
            }
        }

        // When every known function is decoded, the functions found since the last
        // match are matched against the signature files. These include functions
        // found by a raw-image crawl, call targets, and pointer discoveries.
        let drained = {
            let q = self.queue.lock().unwrap();
            q.pending.is_empty() && q.in_flight.is_empty()
        };
        let mut changed = changed;
        if drained && crate::analysis::open::identification_owed(&program, created) {
            crate::analysis::open::identify(
                &mut program,
                created,
                source,
                &mut notes,
                &self.cancel,
                true,
            )?;
            changed = true;
        }
        if drained {
            self.queue.lock().unwrap().unmatched = false;
        }
        let snapshot_started = Instant::now();
        let view = ProgramView::new(program).map_err(str::to_owned)?;
        let snapshot_seconds = snapshot_started.elapsed().as_secs_f64();
        *self.overhead.lock().unwrap() = cloned + decoded.elapsed();
        Ok(Batch {
            view,
            snapshot_seconds,
            notes,
            attempted,
            changed,
        })
    }
}

/// Saves `program` and `notes` to the analysis cache for `source`.
///
/// The caller runs this after publishing a batch, serialized with later decode batches.
///
/// # Errors
///
/// Returns an error if the cache cannot be written.
pub fn checkpoint(
    program: &Program,
    source: std::path::PathBuf,
    notes: Vec<String>,
) -> Result<(), String> {
    let entry = crate::analysis::open::cached_entry(&program.image)
        .unwrap_or_else(|| program.functions.first().map_or(0, |f| f.start));
    // The cache never stores mapped bytes. Clearing them on this copy lets the cache
    // writer serialize it directly instead of cloning the program again to strip them.
    let mut program = program.clone();
    program.memory.clear();
    crate::analysis::open::save_cache(&crate::analysis::open::OpenedProgram {
        program,
        source,
        entry,
        engine_version: kirin_analysis::TESTED_VERSION.into(),
        analysis_version: crate::analysis::open::ANALYSIS_VERSION,
        notes,
    })
}

/// Returns the range decoded by the job starting at `function`, and the functions it covers.
///
/// A job covers one of the following:
///
/// - the code of a seed;
///
/// - a group of touching known functions within 64 KiB, which on a raw image continues
///   into the gap after the group.
///
/// `join` claims each next function the group may take, and returning false ends the group.
/// `crawl` claims the gap after a raw-image group.
fn job_range(
    program: &kirin_core::program::Program,
    ranges: &[crate::knowledge::ClassifiedRange],
    function: u64,
    seed: bool,
    mut join: impl FnMut(u64) -> bool,
    crawl: impl FnOnce(u64) -> bool,
) -> (std::ops::Range<u64>, Vec<u64>) {
    let first = program.functions.partition_point(|f| f.start < function);
    let mut end = if seed {
        super::seed_end(program, function)
    } else {
        program.functions[first].end
    };
    let mut group = vec![function];

    // Only join touching known functions. Never sweep an intervening gap,
    // data object or manually classified range to save a process launch.
    for f in &program.functions[first + usize::from(!seed)..] {
        if seed
            || f.start != end
            || f.end - function > 64 * 1024
            || ranges
                .iter()
                .any(|r| r.range.start < f.end && r.range.end > f.start)
            || super::data_overlaps(program, f.start..f.end)
            || !join(f.start)
        {
            break;
        }
        group.push(f.start);
        end = f.end;
    }

    // Function extents in a raw image come from control flow, so the gap after the
    // group holds undiscovered code or data. Decoding continues into the gap up to
    // the next function, and the crawl decides what it holds.
    if program.raw_image.is_some() && program.analysis.is_some() && !seed {
        let next = program
            .functions
            .iter()
            .map(|f| f.start)
            .chain(kirin_analysis::free_seeds(program))
            .filter(|start| *start >= end)
            .min()
            .unwrap_or(u64::MAX);
        let mapped = program.mapped_end(function, true).unwrap_or(end);
        let manual = ranges
            .iter()
            .any(|r| r.range.start < next && r.range.end > end);
        let gap = next.min(mapped);
        if !manual && gap > end && crawl(end) {
            end = gap.min(function.saturating_add(64 * 1024)).max(end);
        }
    }
    (function..end, group)
}

//
// MARK: Allowance
//
/// Memory limit for Kirin's own analysis.
///
/// Background decoding pauses beyond this limit, so a large binary can use the machine
/// without running it out of memory.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Allowance {
    /// Allows Kirin up to 60% of the machine memory.
    ///
    /// A tenth of the machine memory, at least 1 GiB, stays available to the engines and
    /// everything else.
    #[default]
    Automatic,

    /// Allows Kirin up to this many bytes, with the same reserve as `Automatic`.
    Limit(u64),

    /// Never pauses for memory.
    Unlimited,
}

static ALLOWANCE: std::sync::RwLock<Allowance> = std::sync::RwLock::new(Allowance::Automatic);

/// Sets the memory allowance for background decoding.
///
/// The new allowance applies from the next batch.
pub fn set_allowance(allowance: Allowance) {
    *ALLOWANCE.write().unwrap() = allowance;
}

fn allowance() -> Allowance {
    *ALLOWANCE.read().unwrap()
}

/// Returns the automatic allowance on this machine in bytes, for display.
///
/// Returns `None` if the platform does not report total memory.
pub fn automatic_allowance() -> Option<u64> {
    kirin_analysis::memory_now()
        .total
        .map(|total| total / 10 * 6)
}

/// Returns `true` if analysis holding `memory` is past `allowance`.
///
/// After the user resumes past the allowance (`resumed`), analysis continues for one more
/// step beyond the memory use at that time.
/// A step is a twentieth of the machine memory, at least 1 GiB.
fn over_allowance(
    allowance: Allowance,
    memory: kirin_analysis::Memory,
    resumed: Option<kirin_analysis::Memory>,
) -> bool {
    const GIB: u64 = 1 << 30;
    let total = memory.total.unwrap_or(0);
    let step = (total / 20).max(GIB);
    let (cap, reserve) = match allowance {
        Allowance::Unlimited => return false,
        Allowance::Automatic => (total / 10 * 6, (total / 10).max(GIB)),
        Allowance::Limit(bytes) => (bytes, (total / 10).max(GIB)),
    };
    let (cap, reserve) = match resumed {
        Some(resumed) => (
            cap.max(resumed.resident.unwrap_or(0)).saturating_add(step),
            reserve
                .min(resumed.available.unwrap_or(u64::MAX))
                .saturating_sub(step)
                .max(GIB / 2),
        ),
        None => (cap, reserve),
    };

    // A platform that reports no memory figures never pauses analysis.
    memory
        .resident
        .is_some_and(|resident| cap > 0 && resident > cap)
        || memory
            .available
            .is_some_and(|available| available < reserve)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn initial_queue_preserves_navigation_and_pause_during_preparation() {
        let analysis = BackgroundAnalysis::default();
        let mut program = kirin_core::program::sample();
        program.instructions.clear();
        let initial = InitialQueue::new(&program, &[]);
        let priority = *initial.all.last().unwrap();
        analysis.retry(priority);
        analysis.toggle_pause();
        analysis.install_initial(initial, &[]);
        assert!(analysis.take().is_none());
        analysis.toggle_pause();
        assert_eq!(analysis.take(), Some((priority, true)));
    }

    #[test]
    fn initial_queue_does_not_install_superseded_exclusions() {
        let analysis = BackgroundAnalysis::default();
        let mut program = kirin_core::program::sample();
        program.instructions.clear();
        let ranges = [ClassifiedRange {
            range: 0..u64::MAX,
            classification: crate::knowledge::Classification::Undefined,
        }];
        analysis.reconcile_assertions(&ranges);
        let initial = InitialQueue::new(&program, &ranges);
        assert!(!initial.excluded.is_empty());
        let first = *initial.all.first().unwrap();
        analysis.reconcile_assertions(&[]);
        analysis.install_initial(initial, &ranges);
        assert_eq!(analysis.progress().completed, 0);
        assert_eq!(analysis.take(), Some((first, false)));
    }

    #[test]
    fn prefetch_does_not_consume_jobs_and_obeys_pause() {
        let analysis = BackgroundAnalysis::default();
        let mut program = kirin_core::program::sample();
        program.instructions.clear();
        analysis.install_initial(InitialQueue::new(&program, &[]), &[]);
        let priority = *analysis.queue.lock().unwrap().pending.last().unwrap();
        analysis.prioritize(Some(priority));
        let jobs = analysis.upcoming(&program, &[], 1);
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].start, priority);
        assert_eq!(analysis.progress().completed, 0);
        analysis.toggle_pause();
        assert!(analysis.upcoming(&program, &[], 32).is_empty());
        analysis.toggle_pause();
        assert_eq!(analysis.take(), Some((priority, true)));
    }

    #[test]
    fn allocation_pause_requeues_the_unpublished_batch_without_failed_functions() {
        let analysis = BackgroundAnalysis::default();
        {
            let mut queue = analysis.queue.lock().unwrap();
            queue.initialized = true;
            queue.total = 3;
            queue.pending.insert(30);
            queue.attempted.extend([10, 20]);
            queue.failed.insert(10);
            queue.in_flight.insert(20);
        }

        analysis.pause_for_allocation(&[10], &[20]);
        let progress = analysis.progress();
        assert!(progress.paused && progress.budget_paused);
        assert!(!progress.stopped);
        assert_eq!(progress.completed, 0);
        assert_eq!(progress.failed, 0);
        assert!(!analysis.idle());
        assert!(analysis.take().is_none());
        {
            let queue = analysis.queue.lock().unwrap();
            assert_eq!(queue.pending, BTreeSet::from([10, 20, 30]));
            assert!(queue.in_flight.is_empty());
        }

        analysis.toggle_pause();
        assert!(!analysis.progress().paused);
        assert_eq!(analysis.take(), Some((10, false)));
    }

    #[test]
    fn memory_allowance_pauses_before_the_machine_runs_short() {
        const GIB: u64 = 1 << 30;
        let at = |resident: u64, available: u64| kirin_analysis::Memory {
            resident: Some(resident * GIB),
            available: Some(available * GIB),
            total: Some(32 * GIB),
        };

        // Automatic: Kirin up to 60% (19.2 GiB), 3.2 GiB kept available.
        assert!(!over_allowance(Allowance::Automatic, at(8, 16), None));
        assert!(over_allowance(Allowance::Automatic, at(20, 10), None));
        assert!(over_allowance(Allowance::Automatic, at(4, 3), None));
        assert!(over_allowance(Allowance::Limit(4 * GIB), at(5, 16), None));
        assert!(!over_allowance(Allowance::Unlimited, at(31, 0), None));

        // Resuming goes on by a step (1.6 GiB here) from where it stood.
        let resumed = Some(at(20, 10));
        assert!(!over_allowance(Allowance::Automatic, at(21, 9), resumed));
        assert!(over_allowance(Allowance::Automatic, at(22, 8), resumed));
        let resumed = Some(at(4, 3));
        assert!(!over_allowance(Allowance::Automatic, at(5, 2), resumed));
        assert!(over_allowance(Allowance::Automatic, at(5, 1), resumed));

        // Nothing reported, nothing paused.
        assert!(!over_allowance(
            Allowance::Automatic,
            kirin_analysis::Memory::default(),
            None
        ));
    }

    #[test]
    fn budget_resume_is_shared_but_reopened_sessions_have_independent_cancellation() {
        let original = BackgroundAnalysis::default();
        let second_view = original.clone();
        {
            let mut q = original.queue.lock().unwrap();
            q.paused = true;
            q.budget_pause = true;
        }
        assert!(second_view.progress().budget_paused);
        second_view.toggle_pause();
        assert!(!original.progress().paused);
        assert!(original.queue.lock().unwrap().resumed.is_some());
        original.cancel();
        let reopened = BackgroundAnalysis::default();
        assert!(second_view.is_cancelled());
        assert!(!reopened.is_cancelled());
        assert!(!original.same_session(&reopened));
    }

    #[test]
    fn navigation_priority_has_fairness_and_pause_retry_work() {
        let a = BackgroundAnalysis::default();
        {
            let mut q = a.queue.lock().unwrap();
            q.initialized = true;
            q.pending = (1..=20).collect();
            q.total = 20;
        }

        for address in 10..18 {
            a.prioritize(Some(address));
            assert_eq!(a.take().map(|(job, _)| job), Some(address));
        }

        a.prioritize(Some(18));
        assert_eq!(a.take().map(|(job, _)| job), Some(1));
        a.toggle_pause();
        assert_eq!(a.take().map(|(job, _)| job), None);
        a.toggle_pause();
        assert_eq!(a.take().map(|(job, _)| job), Some(18));
        a.retry(10);
        assert_eq!(a.take().map(|(job, _)| job), Some(10));
        assert_eq!(a.progress().completed, 0);
        a.queue.lock().unwrap().in_flight.clear();
        assert_eq!(a.progress().completed, 10);
    }

    #[test]
    fn rejected_completion_requeues_for_latest_assertions() {
        let a = BackgroundAnalysis::default();
        {
            let mut q = a.queue.lock().unwrap();
            q.pending.insert(0x1000);
            q.total = 1;
            q.initialized = true;
        }

        assert_eq!(a.take().map(|(job, _)| job), Some(0x1000));
        let batch = Batch {
            view: ProgramView::new(kirin_core::program::sample()).unwrap(),
            notes: vec![],
            attempted: vec![0x1000],
            changed: false,
            snapshot_seconds: 0.,
        };

        a.queue.lock().unwrap().in_flight.clear();
        a.reject(&batch);
        assert!(!a.attempted(0x1000));
        assert!(!a.idle());
        assert_eq!(a.take().map(|(job, _)| job), Some(0x1000));
    }
}
