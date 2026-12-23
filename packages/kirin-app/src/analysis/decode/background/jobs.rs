//! Job selection and parallel decoding for background decoding batches.

use super::BackgroundAnalysis;
use crate::analysis::decode;
use crate::analysis::messages::error_text;
use crate::knowledge::ClassifiedRange;
use kirin_core::{note::Note, program::Program};
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

impl BackgroundAnalysis {
    // Decodes queued jobs into `program` until `budget` has passed since `started`.
    //
    // This thread chooses jobs while worker threads decode them from the same program, so a
    // slow job does not hold up the others. The decoded code is added to `program` once
    // every job has finished.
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
        self.in_flight_done
            .store(0, std::sync::atomic::Ordering::Relaxed);
        // There are twice as many workers as engines so that Kirin converts engine output while
        // the engines work.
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
                    let in_flight_done = &self.in_flight_done;
                    scope.spawn(move || {
                        // Workers take the scheduling priority of background engines. On Linux,
                        // foreground work then runs first.
                        kirin_analysis::yield_thread_to_foreground();
                        loop {
                            // This is a separate statement so that the lock is released before the
                            // job is decoded.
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
                            let completed = if result.is_ok() { job.group.len() } else { 1 };
                            in_flight_done
                                .fetch_add(completed, std::sync::atomic::Ordering::Relaxed);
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

                    // A priority job ends the choice of jobs. The function the user views is then
                    // published as soon as it is decoded.
                    if priority {
                        break;
                    }
                }
                drop(jobs);
                outcomes.iter().collect()
            })
        };

        let result = self.finish_jobs(program, session, outcomes, done);
        self.in_flight_done
            .store(0, std::sync::atomic::Ordering::Relaxed);
        result
    }

    // Adds the decoded code to `program` and records which functions each job
    // completed. A job whose first function is not complete counts as a failed attempt. Later
    // group members that are not complete are queued again on their own.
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
                    done.notes.push(Note::AutomaticDecodingFailed {
                        address: job.range.start,
                        failure: (&error).into(),
                    });
                    finished.push((job, false));
                }
            }
        }
        if !decoded.is_empty() {
            // Data items in the baseline are derived, and user data is layered over them later.
            // Automatic data therefore gives way to decoded code. Inference rebuilds whatever the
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
                    self.in_flight_done
                        .store(0, std::sync::atomic::Ordering::Relaxed);
                    self.pause_for_allocation(&done.attempted, &groups);
                    return Err(tr!("analysis-paused-error", error = error.to_string()));
                }
                // The batch stops here. Its functions are queued again for a retry.
                self.in_flight_done
                    .store(0, std::sync::atomic::Ordering::Relaxed);
                self.requeue(&groups);
                return Err(error_text(&error));
            }
        }

        for (job, successful) in finished {
            for (index, address) in job.group.into_iter().enumerate() {
                {
                    // Decrement while holding the queue lock so `progress()` never double-counts
                    // an address that was just removed from `in_flight`.
                    let mut q = self.queue.lock().unwrap();
                    q.in_flight.remove(&address);
                    if successful || index == 0 {
                        let _ = self.in_flight_done.try_update(
                            std::sync::atomic::Ordering::Relaxed,
                            std::sync::atomic::Ordering::Relaxed,
                            |n| Some(n.saturating_sub(1)),
                        );
                    }
                }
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

    // Takes the next job from the queue. The flag is set if the job is the priority function.
    //
    // Only functions at or after `from` are taken, apart from the priority function. Taking a
    // function moves `from` past it. Returns `None` when no such function is ready.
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
        // order, so the queue is scanned past the functions it has not reached yet. If the
        // priority function is not reached, the walk is told to prioritize it next.
        let ready = |start: u64| walked.read().unwrap().ready(start);
        let claimed = |start: u64| planned.iter().any(|range| range.contains(&start));
        loop {
            // This is a separate statement so that the queue is unlocked before prioritizing the walk.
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
            // analysis has since made a function or reached is skipped. A function queued again
            // is decoded again, and only a user classification excludes it.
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

// Decoding job covering a group of functions or a seed's code as one range.
struct Job {
    seed: bool,
    range: std::ops::Range<u64>,
    group: Vec<u64>,
}

// Result of one batch of jobs. It includes the notes that the jobs produced.
#[derive(Default)]
pub(super) struct Outcome {
    // Functions and seeds that the batch finished, whether decoding succeeded or failed.
    pub(super) attempted: Vec<u64>,
    pub(super) notes: Vec<Note>,
}

/// Returns the range that the job starting at `function` decodes, with the functions in that range.
///
/// A job covers one of these:
///
/// - The code of a seed.
/// - A group of touching known functions within 64 KiB.
/// - A single function of a raw image. Its code extends to the next function.
///
/// `join` claims each next function that the group may take. The group ends when `join` returns
/// `false`.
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

    // In a raw image, each function is a job of its own. The code of a raw function extends to the
    // next function. A group would decode a range that depends on which neighbours the walk has
    // made ready.
    if seed || raw {
        return (function..end, group);
    }

    // Only touching known functions are joined. A gap, a data object, or a manually classified
    // range is never swept into a group to save a decode request.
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
