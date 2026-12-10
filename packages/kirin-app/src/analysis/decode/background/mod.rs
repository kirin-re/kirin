//! Background analysis worker that decodes a program incrementally in batches.
//!
//! Each batch starts from the published baseline, decodes queued functions, merges what the
//! engine's reference walk found meanwhile (`walk`), runs the whole-program passes, and
//! returns a new `ProgramView` for the caller to publish.

use crate::{knowledge::ClassifiedRange, program_view::ProgramView};
use kirin_core::program::Program;
use std::{
    collections::BTreeSet,
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

pub mod allowance;
mod jobs;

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

    /// Functions found from code pointers in data.
    ///
    /// The reference walk follows no pointers in data, so these are roots of the walk.
    pointed: BTreeSet<u64>,

    /// If true, the project has seeds that the baseline has not grown from yet.
    unseeded: bool,

    /// If true, user-created functions are waiting for signature matching.
    unmatched: bool,

    /// If true, the program changed since code pointers in data were last read.
    undiscovered: bool,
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
    references: Arc<super::walk::References>,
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
    /// Snapshot of the changed program, or `None` if the batch changed nothing.
    pub view: Option<ProgramView>,

    /// Diagnostics to show the user.
    pub notes: Vec<String>,

    /// Addresses this batch finished, which `BackgroundAnalysis::reject` requeues.
    pub attempted: Vec<u64>,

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
        self.references.stop();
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
            && ((q.pending.is_empty()
                && q.in_flight.is_empty()
                && !q.unseeded
                && !q.unmatched
                && !q.undiscovered
                && !self.references.busy())
                || q.stopped)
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

    /// Claims the next job that `ready` accepts, returning its address and whether it is the
    /// prioritized job.
    ///
    /// Apart from the prioritized job, only jobs at or after `from` are considered. Jobs that
    /// `ready` rejects stay queued.
    fn take(&self, from: u64, ready: impl Fn(u64) -> bool) -> Option<(u64, bool)> {
        let mut q = self.queue.lock().unwrap();
        if q.paused || q.stopped {
            return None;
        }
        let priority = q
            .priority
            .filter(|p| q.pending.contains(p) && q.priority_streak < 8 && ready(*p));
        let next = priority.or_else(|| q.pending.range(from..).copied().find(|a| ready(*a)))?;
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
    /// A batch decodes for 250 ms to 8 s. Programs with slow whole-program passes get the
    /// longer budgets.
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
        let mut notes = Vec::new();
        if program.seeds != *seeds {
            self.add_seeds(&mut program, seeds);
        }
        self.pause_over_allowance(&mut notes);

        let mut session = self.session.lock().unwrap();
        let initializing = session.is_none();
        if initializing {
            *session = Some(
                kirin_analysis::DecodeSession::new(source, baseline, &self.cancel)
                    .map_err(|e| e.to_string())?,
            );
        }
        let session = session.as_ref().expect("the session was opened above");
        session.verify(baseline).map_err(|e| e.to_string())?;

        // Decoding keeps the code of the walk. The walk starts again when the user creates
        // or removes a function, or when code pointers in data reveal functions. It starts
        // before anything else, because decoding waits for it.
        let functions = created | &self.queue.lock().unwrap().pointed;
        self.references
            .start(session, &program, &functions, &self.cancel)
            .map_err(|error| format!("The reference walk did not start: {error}"))?;

        // Strings come from analysis, so a program that was only loaded has none yet.
        if initializing
            && program.analysis.is_some()
            && program.evidence.strings.is_empty()
            && let Err(error) = session.discover_strings(&mut program, &self.cancel)
        {
            notes.push(format!("Strings unavailable: {error}"));
        }

        // Each batch ends with whole-program work: call targets, inference, and the
        // published snapshot. On a large program this takes seconds. Decoding runs four
        // times as long as that overhead, from 250 ms to 8 s, so the overhead stays near a
        // fifth of the batch.
        let budget = (*self.overhead.lock().unwrap() * 4)
            .clamp(Duration::from_millis(250), Duration::from_secs(8));
        let jobs = self.decode_jobs(&mut program, ranges, session, Instant::now(), budget)?;
        let attempted = jobs.attempted;
        notes.extend(jobs.notes);

        // With nothing to decode, the batch waits for the reference walk instead of
        // publishing an unchanged program at once.
        if attempted.is_empty() {
            self.references.wait(budget);
        }
        if self.cancel.is_cancelled() {
            return Err("Analysis cancelled".into());
        }
        session.verify(baseline).map_err(|e| e.to_string())?;
        let decoded = Instant::now();

        self.follow_walk(&mut program);
        let changed = program.revision != baseline.revision;

        // References feed none of the whole-program passes below, so merging them alone
        // publishes the batch without running the passes.
        let (walked, walk_notes) = self.references.merge(&mut program);
        notes.extend(walk_notes);
        if walked {
            program.revision += 1;
        }
        if changed {
            self.run_passes(&mut program, initializing);
        }

        let mut changed = changed || walked;
        if changed {
            self.queue.lock().unwrap().undiscovered = true;
        }
        changed |= self.match_settled(&mut program, session, source, created, &mut notes)?;
        let snapshot_started = Instant::now();
        let view = changed
            .then(|| ProgramView::new(program).map_err(str::to_owned))
            .transpose()?;
        let snapshot_seconds = snapshot_started.elapsed().as_secs_f64();
        *self.overhead.lock().unwrap() = cloned + decoded.elapsed();
        Ok(Batch {
            view,
            snapshot_seconds,
            notes,
            attempted,
        })
    }

    // Adds the project seeds that `program` lacks and queues the code they start.
    //
    // Each seed bounds the code of the other seeds, so all seeds are added before any job
    // is chosen.
    fn add_seeds(
        &self,
        program: &mut Program,
        seeds: &std::collections::BTreeMap<u64, Option<String>>,
    ) {
        let added: Vec<_> = seeds
            .iter()
            .filter(|(address, isa)| program.seeds.get(address) != Some(isa))
            .map(|(address, isa)| (*address, isa.clone()))
            .collect();
        program.seeds = seeds.clone();
        let mut queued = Vec::new();
        for (address, isa) in added {
            queued.extend(super::seed_job(program, address, isa.as_deref()));
        }
        program.revision += 1;
        {
            let mut q = self.queue.lock().unwrap();
            q.priority = queued.first().copied().or(q.priority);
            q.priority_streak = 0;
            q.stopped = false;
            q.unseeded = false;
        }
        self.reopen(&queued, []);
    }

    // Runs the work that waits for a settled program, and returns `true` if it changed
    // `program`.
    //
    // Code pointers in data reveal functions that no call reaches. They are read once every
    // known function is decoded and the walk has ended, so which pointers count as code does
    // not depend on timing. When every known function is decoded, the functions found since
    // the last match are matched against the signature files. These include functions found
    // by the walk of a raw image, call targets, and pointer discoveries.
    fn match_settled(
        &self,
        program: &mut Program,
        session: &kirin_analysis::DecodeSession,
        source: &Path,
        created: &std::collections::BTreeSet<u64>,
        notes: &mut Vec<String>,
    ) -> Result<bool, String> {
        let drained = || {
            let q = self.queue.lock().unwrap();
            q.pending.is_empty() && q.in_flight.is_empty()
        };
        let mut changed = false;
        if drained()
            && !self.references.busy()
            && std::mem::take(&mut self.queue.lock().unwrap().undiscovered)
        {
            changed |= self.discover_pointed(program, session, notes)?;
        }
        // Pointer discovery queues the functions it finds, so the queue is read again.
        if !drained() {
            return Ok(changed);
        }
        if crate::analysis::open::identification_owed(program, created) {
            crate::analysis::open::identify(program, created, source, notes, &self.cancel, true)?;
            changed = true;
        }
        self.queue.lock().unwrap().unmatched = false;
        Ok(changed)
    }

    // Queues the functions that the reference walk found or grew since the last batch.
    fn follow_walk(&self, program: &mut Program) {
        let code = self.references.code();
        let grown = self.references.grown();
        let code = code.read().unwrap();

        // A raw image holds no functions of its own: they are the entries of the walk.
        if program.raw_image.is_some() {
            let entries = super::walk_entries(program, &code);
            self.reopen(&entries.added, entries.changed);
        }

        // A function decoded before the walk reached all of its code is decoded again, where
        // that code is missing from the listing or reads differently there.
        let grown = super::owners(program, &super::unlisted(program, &code, grown));
        let stale: Vec<_> = {
            let q = self.queue.lock().unwrap();
            grown
                .into_iter()
                .filter(|function| q.attempted.contains(function))
                .collect()
        };
        self.reopen(&[], stale);
    }

    // Runs the whole-program passes over a changed program: call targets, ISA modes of
    // pointed functions, and data and noreturn inference.
    fn run_passes(&self, program: &mut Program, initializing: bool) {
        let calls = super::call_targets(program);
        let remoded = super::pointer_modes(program);
        if !remoded.is_empty() {
            program.revision += 1;
        }
        self.reopen(&calls.added, calls.changed.into_iter().chain(remoded));
        let finished = self.queue.lock().unwrap().pending.is_empty();
        let mut inferred = self.inferred.lock().unwrap();

        // Inference reads the whole program, which takes most of a second on a large
        // program. It runs at most every 2 s and never more than an eighth of the time.
        // A program that was only loaded gets no data analysis, although code the
        // user disassembles there still decodes.
        if program.analysis.is_some()
            && (initializing
                || finished
                || inferred
                    .is_none_or(|(at, took)| at.elapsed() >= Duration::from_secs(2).max(took * 8)))
        {
            let started = Instant::now();
            crate::analysis::data::infer(program);
            crate::analysis::noreturn::infer(program);
            *inferred = Some((Instant::now(), started.elapsed()));

            // Pointers typed by inference may determine the ISA mode of functions.
            let remoded = super::pointer_modes(program);
            if !remoded.is_empty() {
                program.revision += 1;
                self.reopen(&[], remoded);
            }
        }
    }

    // Adds the functions that code pointers in data reveal, and returns `true` if there
    // were any.
    fn discover_pointed(
        &self,
        program: &mut Program,
        session: &kirin_analysis::DecodeSession,
        notes: &mut Vec<String>,
    ) -> Result<bool, String> {
        let candidates = super::pointer_seeds(program);
        let seeds: Vec<_> = {
            let mut q = self.queue.lock().unwrap();
            candidates
                .into_iter()
                .filter(|seed| q.seeded.insert(*seed))
                .collect()
        };
        if seeds.is_empty() {
            return Ok(false);
        }
        let span = program.clone();
        let accept = |address: u64| super::code_span(&span, address);
        match session.discover_functions(program, &seeds, &accept, &self.cancel) {
            Ok(added) if !added.is_empty() => {
                let mut q = self.queue.lock().unwrap();
                q.total += added.len();
                q.pointed.extend(added.iter().copied());
                q.pending.extend(added);
                Ok(true)
            }
            Ok(_) => Ok(false),
            Err(kirin_analysis::Error::Cancelled) => Err("Analysis cancelled".into()),
            Err(error) => {
                notes.push(format!("Function discovery from code pointers: {error}"));
                Ok(false)
            }
        }
    }

    // Queues the new functions `added` and the functions `changed` to be decoded again.
    fn reopen(&self, added: &[u64], changed: impl IntoIterator<Item = u64>) {
        let mut q = self.queue.lock().unwrap();
        q.total += added.len();
        for address in added.iter().copied().chain(changed) {
            if !q.excluded.contains(&address) {
                q.attempted.remove(&address);
                q.failed.remove(&address);
                q.pending.insert(address);
            }
        }
    }

    // Returns `functions`, which a job claimed but did not decode, to the queue.
    fn requeue(&self, functions: &[u64]) {
        let mut q = self.queue.lock().unwrap();
        for function in functions {
            q.attempted.remove(function);
            q.in_flight.remove(function);
            q.pending.insert(*function);
        }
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
        engine_version: kirin_analysis::ENGINE.into(),
        analysis_version: crate::analysis::open::ANALYSIS_VERSION,
        notes,
    })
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
        assert!(analysis.take(0, |_| true).is_none());
        analysis.toggle_pause();
        assert_eq!(analysis.take(0, |_| true), Some((priority, true)));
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
        assert_eq!(analysis.take(0, |_| true), Some((first, false)));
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
        assert!(analysis.take(0, |_| true).is_none());
        {
            let queue = analysis.queue.lock().unwrap();
            assert_eq!(queue.pending, BTreeSet::from([10, 20, 30]));
            assert!(queue.in_flight.is_empty());
        }

        analysis.toggle_pause();
        assert!(!analysis.progress().paused);
        assert_eq!(analysis.take(0, |_| true), Some((10, false)));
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
            assert_eq!(a.take(0, |_| true).map(|(job, _)| job), Some(address));
        }

        a.prioritize(Some(18));
        assert_eq!(a.take(0, |_| true).map(|(job, _)| job), Some(1));
        a.toggle_pause();
        assert_eq!(a.take(0, |_| true).map(|(job, _)| job), None);
        a.toggle_pause();
        assert_eq!(a.take(0, |_| true).map(|(job, _)| job), Some(18));
        a.retry(10);
        assert_eq!(a.take(0, |_| true).map(|(job, _)| job), Some(10));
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

        assert_eq!(a.take(0, |_| true).map(|(job, _)| job), Some(0x1000));
        let batch = Batch {
            view: None,
            notes: vec![],
            attempted: vec![0x1000],
            snapshot_seconds: 0.,
        };

        a.queue.lock().unwrap().in_flight.clear();
        a.reject(&batch);
        assert!(!a.attempted(0x1000));
        assert!(!a.idle());
        assert_eq!(a.take(0, |_| true).map(|(job, _)| job), Some(0x1000));
    }
}
