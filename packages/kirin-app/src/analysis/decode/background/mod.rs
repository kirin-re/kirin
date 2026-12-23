//! Background worker that decodes a program incrementally in batches.
//!
//! Each batch starts from the published baseline and decodes queued functions. It then merges the
//! references that the engine's reference walk found in the meantime (`walk`) and runs the
//! whole-program passes. A batch that changed the program returns a `ProgramView` for the caller to
//! publish.

use crate::analysis::messages::error_text;
use crate::{knowledge::ClassifiedRange, program_view::ProgramView};
use kirin_core::{note::Note, program::Program};
use std::{
    collections::BTreeSet,
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

pub mod allowance;
mod jobs;

//
// MARK: Job queue
//

/// Job queue of a background session. It is shared through the mutex in `BackgroundAnalysis`.
#[derive(Default)]
struct Queue {
    /// If true, the initial queue has been installed.
    initialized: bool,

    /// Functions excluded from decoding by a user classification.
    excluded: BTreeSet<u64>,

    /// Classified ranges the queue was last reconciled against.
    ranges: Vec<ClassifiedRange>,

    /// If true, analysis is paused because it reached its memory allowance.
    budget_pause: bool,

    /// Memory use when the user last resumed past the allowance.
    ///
    /// Analysis continues from this point for one more step before it pauses again.
    resumed: Option<kirin_analysis::Memory>,

    /// Addresses waiting to be decoded.
    pending: BTreeSet<u64>,

    /// Addresses taken for decoding since they were last queued again.
    attempted: BTreeSet<u64>,

    /// Address of the job to run next. It is usually the function that the user views.
    priority: Option<u64>,

    /// Number of consecutive priority jobs. At eight, the next job comes from queue order.
    priority_streak: usize,

    /// Number of addresses queued since the session started.
    total: usize,

    /// Addresses whose decoding failed.
    failed: BTreeSet<u64>,

    /// Addresses taken for decoding that have not finished yet.
    in_flight: BTreeSet<u64>,

    /// Code pointers already passed to function discovery. Each one is tried only once.
    seeded: BTreeSet<u64>,

    /// Functions found from code pointers in data.
    ///
    /// The reference walk does not follow pointers in data, so these functions are roots of the
    /// walk.
    pointed: BTreeSet<u64>,

    /// If true, the project has seeds that the baseline has not grown from yet.
    unseeded: bool,

    /// If true, some functions are waiting for signature matching.
    unmatched: bool,

    /// If true, the program changed since code pointers in data were last read.
    undiscovered: bool,

    /// If true, analysis is paused by the user or by the memory allowance.
    paused: bool,

    /// If true, analysis stopped after an error and waits for new work.
    stopped: bool,
}

/// Starting contents of the job queue, built before the queue lock is taken.
///
/// Checking coverage can walk millions of instructions, so the lock is not held during the check.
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

//
// MARK: Sessions
//

/// Handle to a background decoding session.
///
/// Clones share the job queue, so each clone sees the same progress and pauses the same work.
/// Clones also share the decode session and cancellation.
#[derive(Clone, Default)]
pub struct BackgroundAnalysis {
    queue: Arc<Mutex<Queue>>,
    session: Arc<Mutex<Option<kirin_analysis::DecodeSession>>>,
    cancel: kirin_analysis::Cancellation,

    /// Start time and duration of the last data inference run.
    ///
    /// Inference rescans every instruction reference. `run_passes` uses this time to space its runs
    /// by cost.
    inferred: Arc<Mutex<Option<(Instant, Duration)>>>,

    /// Time that the last batch spent outside decoding.
    ///
    /// This includes cloning the program, the whole-program passes, and building the snapshot.
    /// Batches decode for longer when this overhead is large.
    overhead: Arc<Mutex<Duration>>,
    /// Addresses finished by workers in the running batch before the batch commits.
    in_flight_done: Arc<std::sync::atomic::AtomicUsize>,

    references: Arc<super::walk::References>,
}

/// Progress counters of background decoding. The status bar shows them.
#[derive(Clone, Copy, Default)]
pub struct Progress {
    /// Number of queued addresses that were attempted and are no longer in flight.
    pub completed: usize,

    /// Number of addresses queued since the session started.
    pub total: usize,

    /// Number of addresses whose decoding failed.
    pub failed: usize,

    /// If true, analysis is paused by the user or by the memory allowance.
    pub paused: bool,

    /// If true, the analysis paused because it reached the memory allowance.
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
    pub notes: Vec<Note>,

    /// Addresses that this batch finished. `BackgroundAnalysis::reject` queues them again.
    pub attempted: Vec<u64>,

    /// Seconds spent building `view`.
    pub snapshot_seconds: f64,
}

impl BackgroundAnalysis {
    /// Returns `true` if `other` is a clone of this handle with the same queue.
    pub fn same_session(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.queue, &other.queue)
    }

    /// Cancels the session and any engine work in progress.
    pub fn cancel(&self) {
        self.cancel.cancel();
        self.references.stop();
    }

    /// Returns `true` if the session was cancelled.
    pub fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }

    /// Sets the address of the job to run next.
    ///
    /// This is usually the function that the user is viewing. Passing `None` clears the priority. After eight consecutive priority jobs, the next job
    /// comes from queue order instead so that the rest of the queue moves.
    pub fn prioritize(&self, address: Option<u64>) {
        self.queue.lock().unwrap().priority = address;
    }

    /// Pauses or resumes analysis.
    ///
    /// Resuming from a memory-allowance pause saves the current memory use. Analysis then continues
    /// for one more step past the allowance.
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
        let committed = q.attempted.len() - q.in_flight.len();
        let live = self
            .in_flight_done
            .load(std::sync::atomic::Ordering::Relaxed);
        Progress {
            completed: (committed + live).min(q.total),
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

    /// Queues `function` for decoding again, makes it the next job, and clears a stop.
    pub fn retry(&self, function: u64) {
        let mut q = self.queue.lock().unwrap();
        q.attempted.remove(&function);
        q.failed.remove(&function);
        q.pending.insert(function);
        q.priority = Some(function);
        q.stopped = false;
    }

    /// Queues again every address that a discarded batch attempted.
    ///
    /// The caller discards a batch whose baseline or knowledge changed while it ran.
    pub fn reject(&self, batch: &Batch) {
        let mut q = self.queue.lock().unwrap();

        for function in &batch.attempted {
            q.attempted.remove(function);
            q.failed.remove(function);
            q.excluded.remove(function);
            q.pending.insert(*function);
        }
    }

    /// Updates the classified ranges used to skip addresses in automatic decoding.
    ///
    /// When `ranges` differ from the current ones, every excluded address is queued again so that
    /// the next batch checks it again.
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

    /// Sets whether the project has seeds that the baseline lacks.
    ///
    /// When new seeds appear, a stopped analysis resumes to decode the program from them.
    pub fn reconcile_seeds(&self, unseeded: bool) {
        let mut q = self.queue.lock().unwrap();
        if unseeded && !q.unseeded {
            q.stopped = false;
        }
        q.unseeded = unseeded;
    }

    /// Sets whether some functions still need signature matching.
    ///
    /// See `open::identification_owed` for which functions count. When matching becomes owed, a
    /// stopped analysis resumes so that it matches them.
    pub fn reconcile_unmatched(&self, unmatched: bool) {
        let mut q = self.queue.lock().unwrap();
        if unmatched && !q.unmatched {
            q.stopped = false;
        }
        q.unmatched = unmatched;
    }

    // Leaves the last published snapshot in place and queues the functions of the unpublished batch
    // again for after the user resumes.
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

    /// Stops analysis. Analysis resumes after a retry, or after new seeds or functions are added.
    pub fn stop(&self) {
        self.queue.lock().unwrap().stopped = true;
    }

    /// Returns `true` once the queue is initialized and either empty or stopped.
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

        // The classified ranges may change while coverage is being checked. Exclusions computed for
        // the old ranges are then not installed.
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

    /// Claims the next job that `ready` accepts and reports whether it is the priority job.
    ///
    /// Apart from the priority job, only jobs at or after `from` are considered. Jobs that `ready`
    /// rejects remain queued.
    ///
    /// # Returns
    ///
    /// Returns `None` while analysis is paused or stopped, or when no job is ready.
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

    //
    // MARK: Batches
    //

    /// Decodes the next batch of jobs on top of `baseline` and returns the result.
    ///
    /// A batch decodes for four times as long as the overhead of the previous batch, clamped to 250
    /// ms to 8 s.
    ///
    /// `seeds` and `created` come from the project. Seeds that the baseline lacks are added to it,
    /// and their code is queued before any job runs. If the baseline was grown from a seed that the
    /// project has since removed, the caller must rebuild it.
    ///
    /// # Errors
    ///
    /// Returns an error in these cases:
    ///
    /// - The decode session cannot start or no longer matches `baseline`.
    /// - The reference walk cannot start.
    /// - Analysis is cancelled.
    /// - An engine runs out of memory. This also pauses analysis.
    /// - Signature matching fails.
    /// - The snapshot cannot be built (e.g. when the program has no mapped content).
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
                    .map_err(|e| error_text(&e))?,
            );
        }
        let session = session.as_ref().expect("the session was opened above");
        session.verify(baseline).map_err(|e| error_text(&e))?;

        // The walk restarts when its roots change (e.g. when the user creates or removes a
        // function, or when discovery finds functions through code pointers in data). The walk
        // starts before decoding, because decoding waits for it.
        let functions = created | &self.queue.lock().unwrap().pointed;
        self.references
            .start(session, &program, &functions, &self.cancel)
            .map_err(|error| tr!("analysis-note-references-unavailable", error = error))?;

        // Strings come from analysis. A program that was only loaded has none yet.
        if initializing
            && program.analysis.is_some()
            && program.evidence.strings.is_empty()
            && let Err(error) = session.discover_strings(&mut program, &self.cancel)
        {
            notes.push(Note::StringsUnavailable {
                failure: (&error).into(),
            });
        }

        // Each batch ends with whole-program work: call targets, inference, and publishing the
        // snapshot. Decoding runs four times as long as that overhead, clamped to 250 ms to 8 s.
        // The overhead then stays near a fifth of the batch.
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
            return Err(tr!("analysis-cancelled"));
        }
        session.verify(baseline).map_err(|e| error_text(&e))?;
        let decoded = Instant::now();

        self.follow_walk(&mut program);
        let changed = program.revision != baseline.revision;

        // The whole-program passes below do not use references, so a batch that only merges
        // references is published without running the passes.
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
        let view = changed.then(|| ProgramView::new(program)).transpose()?;
        let snapshot_seconds = snapshot_started.elapsed().as_secs_f64();
        *self.overhead.lock().unwrap() = cloned + decoded.elapsed();
        Ok(Batch {
            view,
            snapshot_seconds,
            notes,
            attempted,
        })
    }

    // Adds the project seeds that `program` lacks and queues the code that they start.
    //
    // The code of one seed can end at another seed, so every seed is added before any job is
    // chosen.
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

    // Runs the work that waits for a settled program and returns `true` if it changed `program`.
    //
    // Functions that no call reaches can be found from code pointers in data. Those pointers are
    // read after every known function is decoded and the walk has ended, so the result does not
    // depend on timing. After every known function is decoded, the placeholder functions and
    // user-created functions that are not matched yet are matched against the signature files.
    // Functions that the raw image walk, call targets, and pointer discovery add are placeholders,
    // so they are matched too.
    fn match_settled(
        &self,
        program: &mut Program,
        session: &kirin_analysis::DecodeSession,
        source: &Path,
        created: &std::collections::BTreeSet<u64>,
        notes: &mut Vec<Note>,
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
        // Pointer discovery queues the functions that it finds, so the queue is read again.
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

        // A raw image has no functions of its own, so its functions are the entries of the walk.
        if program.raw_image.is_some() {
            let entries = super::walk_entries(program, &code);
            self.reopen(&entries.added, entries.changed);
        }

        // A function decoded before the walk reached all of its code is decoded again when the
        // listing lacks that code or reads it differently. Functions decoded at startup are
        // included, although they never entered the queue.
        let grown = super::owners(program, &super::unlisted(program, &code, grown));
        let stale: Vec<_> = {
            let q = self.queue.lock().unwrap();
            grown
                .into_iter()
                .filter(|function| !q.pending.contains(function))
                .collect()
        };
        self.reopen(&[], stale);
    }

    // Runs the whole-program passes over a changed program: call targets, ISA modes of pointed
    // functions, and data and noreturn inference.
    fn run_passes(&self, program: &mut Program, initializing: bool) {
        let calls = super::call_targets(program);
        let remoded = super::pointer_modes(program);
        if !remoded.is_empty() {
            program.revision += 1;
        }
        self.reopen(&calls.added, calls.changed.into_iter().chain(remoded));
        let finished = self.queue.lock().unwrap().pending.is_empty();
        let mut inferred = self.inferred.lock().unwrap();

        // Inference reads the whole program. Between runs, it waits at least 2 s and eight times
        // the duration of its last run. The wait is skipped when the queue is empty or the session
        // is starting. Data analysis is skipped for a program that was only loaded, although code that the
        // user disassembles there is still decoded.
        if program.analysis.is_some()
            && (initializing
                || finished
                || inferred
                    .is_none_or(|(at, took)| at.elapsed() >= Duration::from_secs(2).max(took * 8)))
        {
            let started = Instant::now();
            kirin_analysis::data::infer(program);
            kirin_analysis::noreturn::infer(program);
            *inferred = Some((Instant::now(), started.elapsed()));

            // Inference can type pointers in a way that changes the ISA mode of functions.
            let remoded = super::pointer_modes(program);
            if !remoded.is_empty() {
                program.revision += 1;
                self.reopen(&[], remoded);
            }
        }
    }

    // Adds the functions found from code pointers in data and returns `true` if there were any.
    fn discover_pointed(
        &self,
        program: &mut Program,
        session: &kirin_analysis::DecodeSession,
        notes: &mut Vec<Note>,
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
            Err(kirin_analysis::Error::Cancelled) => Err(tr!("analysis-cancelled")),
            Err(error) => {
                notes.push(Note::PointerDiscoveryFailed {
                    failure: (&error).into(),
                });
                Ok(false)
            }
        }
    }

    // Queues the new functions in `added`. Also queues the functions in `changed` to be decoded
    // again.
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

    // Puts `functions`, which a job claimed but did not decode, back in the queue.
    fn requeue(&self, functions: &[u64]) {
        let mut q = self.queue.lock().unwrap();
        for function in functions {
            q.attempted.remove(function);
            q.in_flight.remove(function);
            q.pending.insert(*function);
        }
    }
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
