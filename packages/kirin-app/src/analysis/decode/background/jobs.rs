//! Jobs of a batch: choosing them from the queue and decoding them in parallel.

use super::BackgroundAnalysis;
use crate::analysis::decode;
use crate::knowledge::ClassifiedRange;
use kirin_core::program::Program;
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

impl BackgroundAnalysis {
    // Decodes queued jobs into `program` until `budget` has passed since `started`.
    //
    // This thread chooses jobs while worker threads decode them from the same program, so
    // engines never wait for a slower job beside them. The code of every job is added to
    // `program` at the end in a single pass over its instructions.
    pub(super) fn decode_jobs(
        &self,
        program: &mut Program,
        ranges: &[ClassifiedRange],
        session: &kirin_analysis::DecodeSession,
        started: Instant,
        budget: Duration,
    ) -> Result<Outcome, String> {
        let walked = self.references.code();
        let mut done = Outcome::default();
        // Twice as many workers as engines, so that conversion in Kirin overlaps the engines.
        let workers = 2 * kirin_analysis::background_parallelism();
        let outcomes: Vec<(Job, kirin_analysis::Result<kirin_analysis::Decoded>)> = {
            let program = &*program;
            let walked = &*walked;
            let (jobs, queue) = std::sync::mpsc::sync_channel::<Job>(workers);
            let queue = Mutex::new(queue);
            std::thread::scope(|scope| {
                let (results, outcomes) = std::sync::mpsc::channel();
                for _ in 0..workers {
                    let results = results.clone();
                    let queue = &queue;
                    scope.spawn(move || {
                        kirin_analysis::yield_thread_to_foreground();
                        loop {
                            // A separate statement, so that the lock is released before
                            // the job is decoded.
                            let next = queue.lock().unwrap().recv();
                            let Ok(job) = next else {
                                break;
                            };
                            let code = walked.read().unwrap().within(job.range.clone());
                            let result = session.decode_walked(
                                program,
                                job.range.clone(),
                                &code,
                                &self.cancel,
                            );
                            results
                                .send((job, result))
                                .expect("the batch receives every outcome");
                        }
                    });
                }
                drop(results);

                let mut planned = Vec::new();
                let mut from = 0;
                while !self.cancel.is_cancelled() && started.elapsed() < budget {
                    let Some((job, priority)) =
                        self.next_job(program, ranges, walked, &planned, &mut from, &mut done)
                    else {
                        break;
                    };
                    planned.push(job.range.clone());
                    jobs.send(job).expect("workers run until the queue closes");

                    // The function the user is viewing is published as soon as it is decoded.
                    if priority {
                        break;
                    }
                }
                drop(jobs);
                outcomes.iter().collect()
            })
        };

        self.finish_jobs(program, session, outcomes, done)
    }

    // Adds the code of the decoded jobs to `program`, and records which functions each job
    // completed. A failure on the first function of a job counts as a failed attempt. Later
    // group members that the job did not complete are queued again on their own.
    fn finish_jobs(
        &self,
        program: &mut Program,
        session: &kirin_analysis::DecodeSession,
        outcomes: Vec<(Job, kirin_analysis::Result<kirin_analysis::Decoded>)>,
        mut done: Outcome,
    ) -> Result<Outcome, String> {
        let mut decoded = Vec::new();
        let mut finished = Vec::new();
        for (job, result) in outcomes {
            match result {
                Ok(code) => {
                    decoded.push(code);
                    finished.push((job, true));
                }
                Err(error) => {
                    done.notes.push(format!(
                        "Automatic decoding at 0x{:x}: {error}",
                        job.range.start
                    ));
                    finished.push((job, false));
                }
            }
        }
        if !decoded.is_empty() {
            // All data in this baseline is derived, and user data is layered over it later.
            // Automatic items therefore yield to code, and inference rebuilds whatever the
            // decoded instructions leave free.
            let jobs: Vec<_> = finished
                .iter()
                .filter(|(_, successful)| *successful)
                .map(|(job, _)| job.range.clone())
                .collect();
            std::sync::Arc::make_mut(&mut program.data).retain(|d| {
                let item = d.address..d.address + d.bytes.len() as u64;
                !jobs
                    .iter()
                    .any(|job| item.start < job.end && job.start < item.end)
            });
            if let Err(error) = session
                .apply(program, decoded)
                .map(|notes| done.notes.extend(notes))
            {
                let groups: Vec<_> = finished
                    .iter()
                    .flat_map(|(job, _)| job.group.iter().copied())
                    .collect();
                if let kirin_analysis::Error::Io(error) = &error
                    && error.kind() == std::io::ErrorKind::OutOfMemory
                {
                    self.pause_for_allocation(&done.attempted, &groups);
                    return Err(format!("Automatic analysis paused: {error}"));
                }
                // The batch stops, and a retry takes the functions up again.
                self.requeue(&groups);
                return Err(error.to_string());
            }
        }

        for (job, successful) in finished {
            for (index, address) in job.group.into_iter().enumerate() {
                self.queue.lock().unwrap().in_flight.remove(&address);
                let complete = if job.seed {
                    !decode::undecoded_seed(program, address)
                } else {
                    program
                        .functions
                        .get(program.functions.partition_point(|f| f.start < address))
                        .is_some_and(|f| decode::function_complete(program, f))
                };
                if successful && complete {
                    done.attempted.push(address);
                } else if index == 0 {
                    done.attempted.push(address);
                    self.queue.lock().unwrap().failed.insert(address);
                } else {
                    self.requeue(&[address]);
                }
            }
        }
        Ok(done)
    }

    // Takes the next job from the queue, and whether it holds the function the user views.
    //
    // Only functions at or after `from` are taken, apart from the priority function, and
    // `from` moves past each function taken. Returns `None` when no such function is ready.
    // Functions and seeds that need no decoding are added to `done` on the way.
    fn next_job(
        &self,
        program: &Program,
        ranges: &[ClassifiedRange],
        walked: &std::sync::RwLock<kirin_analysis::references::WalkedCode>,
        planned: &[std::ops::Range<u64>],
        from: &mut u64,
        done: &mut Outcome,
    ) -> Option<(Job, bool)> {
        // Decoding waits until the walk reached a function. The walk does not run in address
        // order, so the queue is scanned past the functions it has not reached yet. A
        // priority function that it has not reached is walked next.
        let ready = |start: u64| walked.read().unwrap().ready(start);
        let claimed = |start: u64| planned.iter().any(|range| range.contains(&start));
        loop {
            // A separate statement, so that the queue is unlocked before the walk is asked.
            let priority = self.queue.lock().unwrap().priority;
            if let Some(priority) = priority
                && !ready(priority)
            {
                self.references.prioritize(priority);
            }
            let taken = {
                let code = walked.read().unwrap();
                self.take(*from, |start| code.ready(start) && !claimed(start))
            };
            let (function, priority) = taken?;
            *from = function + 1;

            // A job is either a function start or a seed outside every function. A seed that
            // analysis has since made a function or reached is skipped. The queue holds only
            // functions to decode, some of them again, so only the classification of the
            // user can exclude one.
            let seed = program
                .functions
                .binary_search_by_key(&function, |f| f.start)
                .is_err();
            let excluded = decode::start_excluded(function, ranges);
            if excluded || (seed && !decode::undecoded_seed(program, function)) {
                done.attempted.push(function);
                let mut q = self.queue.lock().unwrap();
                q.in_flight.remove(&function);
                if excluded {
                    q.excluded.insert(function);
                }
                continue;
            }
            let (range, group) = job_range(program, ranges, function, seed, |start| {
                if !ready(start) || claimed(start) {
                    return false;
                }
                let mut q = self.queue.lock().unwrap();
                if !q.pending.remove(&start) {
                    return false;
                }
                q.attempted.insert(start);
                q.in_flight.insert(start);
                true
            });
            if planned
                .iter()
                .any(|other| other.start < range.end && range.start < other.end)
            {
                self.requeue(&group);
                continue;
            }
            return Some((Job { seed, range, group }, priority));
        }
    }
}

// A group of functions, or the code of a seed, decoded as one range.
struct Job {
    seed: bool,
    range: std::ops::Range<u64>,
    group: Vec<u64>,
}

// What the jobs of a batch attempted, and their notes.
#[derive(Default)]
pub(super) struct Outcome {
    // Functions and seeds the batch is done with, whether decoded or failed.
    pub(super) attempted: Vec<u64>,
    pub(super) notes: Vec<String>,
}

/// Returns the range decoded by the job starting at `function`, and the functions it covers.
///
/// A job covers one of the following:
///
/// - the code of a seed;
///
/// - a group of touching known functions within 64 KiB;
///
/// - a single function of a raw image, which holds the code up to the next function.
///
/// `join` claims each next function the group may take, and returning false ends the group.
fn job_range(
    program: &kirin_core::program::Program,
    ranges: &[crate::knowledge::ClassifiedRange],
    function: u64,
    seed: bool,
    mut join: impl FnMut(u64) -> bool,
) -> (std::ops::Range<u64>, Vec<u64>) {
    let first = program.functions.partition_point(|f| f.start < function);
    let raw = program.raw_image.is_some();
    let mut end = if seed {
        decode::code_end(program, function).min(function.saturating_add(64 * 1024))
    } else if raw {
        decode::code_end(program, function)
    } else {
        program.functions[first].end
    };
    let mut group = vec![function];

    // In a raw image each function is a job of its own. A raw function holds the code up to
    // the next function, so a group would decode a range that depends on which neighbours
    // the walk has made ready.
    if seed || raw {
        return (function..end, group);
    }

    // Only join touching known functions. Never sweep an intervening gap,
    // data object or manually classified range to save a process launch.
    for f in &program.functions[first + 1..] {
        if f.start != end
            || f.end - function > 64 * 1024
            || ranges
                .iter()
                .any(|r| r.range.start < f.end && r.range.end > f.start)
            || program.data_overlaps(&(f.start..f.end))
            || !join(f.start)
        {
            break;
        }
        group.push(f.start);
        end = f.end;
    }

    (function..end, group)
}
