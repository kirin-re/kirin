//! Runs the engine's reference walk that background decoding follows.
//!
//! A thread waits on the walk. It adds the code of each answer to the code that decoding
//! keeps, and keeps the references until the next batch merges them into the program it
//! publishes. The walk also starts from the functions the user created, from seeds, from
//! functions found from code pointers in data, and on a raw image from its entry, so it
//! starts again when they change. A walk from more roots keeps the code of the walk it
//! replaces.

use kirin_analysis::{
    Cancellation, DecodeSession,
    references::{ReferenceWalk, WalkedCode},
};
use kirin_core::program::{InstructionReferences, Program};
use std::{
    collections::BTreeSet,
    sync::{Arc, Condvar, Mutex, RwLock},
    time::Duration,
};

/// Reference walk of the program that background analysis decodes.
#[derive(Default)]
pub(super) struct References {
    state: Mutex<State>,
    answered: Condvar,
}

enum Answer {
    Provisional(Vec<kirin_core::program::InstructionReference>),
    Complete(InstructionReferences),
}

#[derive(Default)]
struct State {
    /// Addresses the current walk started from besides the entries the engine finds, or
    /// `None` when no walk runs.
    declared: Option<Vec<u64>>,

    /// Counts walks, so that answers of a stopped walk are dropped.
    generation: u64,

    /// Stops the current walk.
    stop: Cancellation,

    /// If true, the current walk ended, with its complete answer or a failure.
    ended: bool,

    /// Answers of the current walk that no batch has merged yet, oldest first.
    answers: Vec<Result<Answer, String>>,

    /// Code the current walk decoded, or `None` before a walk started.
    code: Option<Arc<RwLock<WalkedCode>>>,

    /// Function that decoding waits for, which the current walk takes up next.
    first: Option<u64>,

    /// Instructions and jump tables the walk added to its code since the last batch took
    /// them.
    grown: Vec<u64>,

    /// If true, merges publish the references of the current walk.
    ///
    /// A program that already holds them, or that was only loaded, keeps its references.
    publish: bool,

    /// If true, the next merge drops the references the program had before this walk,
    /// such as those of an earlier walk.
    reset: bool,
}

impl References {
    /// Walks `program` from its entries and from `functions` on a thread, unless the current
    /// walk already starts from the same roots.
    ///
    /// `functions` are the functions that the walk cannot find by itself
    /// ([`kirin_analysis::references::roots`]).
    ///
    /// # Errors
    ///
    /// Returns an error if the engine input for `program` cannot be built.
    pub(super) fn start(
        self: &Arc<Self>,
        session: &DecodeSession,
        program: &Program,
        functions: &BTreeSet<u64>,
        cancel: &Cancellation,
    ) -> Result<(), String> {
        let declared = kirin_analysis::references::roots(program, functions);
        // A walk from more roots reaches all the code of the current walk, so decoding keeps
        // that code. A walk from fewer roots starts over.
        let carried = {
            let state = self.state.lock().unwrap();
            if state.declared.as_ref() == Some(&declared) {
                return Ok(());
            }
            state
                .declared
                .as_ref()
                .filter(|previous| {
                    previous
                        .iter()
                        .all(|root| declared.binary_search(root).is_ok())
                })
                .and(state.code.as_ref())
                .map(|code| code.read().unwrap().continued())
        };
        // Building the walk can read the whole file of a raw image, so it runs unlocked.
        // Only the batch thread starts walks, so the state cannot change meanwhile.
        let walk = session.reference_walk(program, &declared, cancel);

        let mut state = self.state.lock().unwrap();
        state.stop.cancel();
        state.stop = Cancellation::default();
        state.generation += 1;
        state.answers.clear();
        state.code = None;
        state.first = None;
        state.ended = true;
        // A walk that did not start leaves no roots behind, so the next batch tries again.
        state.declared = None;
        let walk = walk.map_err(|error| error.to_string())?;
        state.declared = Some(declared.clone());
        state.publish = program.analysis.is_some()
            && !(program.references.is_complete() && program.references.declared() == declared);
        state.reset = state.publish;
        state.ended = false;
        let code = Arc::new(RwLock::new(carried.unwrap_or_default()));
        state.code = Some(code.clone());
        let (references, generation, stop) = (self.clone(), state.generation, state.stop.clone());
        std::thread::spawn(move || {
            references.wait_on(&walk, generation, &stop, &declared, &code);
        });
        Ok(())
    }

    /// Asks the current walk to take up the function at `start` next.
    ///
    /// The request goes with each answer until the walk has walked the function. The walk
    /// moves the function ahead only while it waits in the walk queue, so a function the
    /// walk has not found yet still waits for a caller to be walked.
    pub(super) fn prioritize(&self, start: u64) {
        self.state.lock().unwrap().first = Some(start);
    }

    /// Stops the current walk.
    pub(super) fn stop(&self) {
        let state = self.state.lock().unwrap();
        state.stop.cancel();
    }

    // Keeps the answers of `walk` until it ends, fails or a newer walk replaces it.
    fn wait_on(
        &self,
        walk: &ReferenceWalk,
        generation: u64,
        stop: &Cancellation,
        declared: &[u64],
        code: &RwLock<WalkedCode>,
    ) {
        loop {
            let first = self.state.lock().unwrap().first;
            let first = first.filter(|&start| !code.read().unwrap().ready(start));
            let mut grown = Vec::new();
            let answer = walk
                .next(first, stop)
                .map(|mut walked| {
                    grown = code.write().unwrap().add(&mut walked);
                    if walked.complete {
                        Answer::Complete(InstructionReferences::complete(
                            walked.references,
                            declared.to_vec(),
                        ))
                    } else {
                        Answer::Provisional(walked.references)
                    }
                })
                .map_err(|error| {
                    // Decoding stops waiting for a walk that failed.
                    code.write().unwrap().end();
                    error.to_string()
                });
            let ended = !matches!(answer, Ok(Answer::Provisional(_)));
            let mut state = self.state.lock().unwrap();
            if state.generation != generation {
                return;
            }
            if state.publish || answer.is_err() {
                state.answers.push(answer);
            }
            state.grown.extend(grown);
            state.ended = ended;
            self.answered.notify_all();
            if ended {
                return;
            }
        }
    }

    /// Takes the addresses of the instructions and jump tables the walk added since the
    /// previous call.
    ///
    /// A function decoded before the walk reached all of its code, such as code behind a
    /// jump table the walk read later, must be decoded again.
    pub(super) fn grown(&self) -> Vec<u64> {
        std::mem::take(&mut self.state.lock().unwrap().grown)
    }

    /// Returns the code the current walk decoded.
    ///
    /// # Panics
    ///
    /// Panics if no walk started.
    pub(super) fn code(&self) -> Arc<RwLock<WalkedCode>> {
        self.state
            .lock()
            .unwrap()
            .code
            .clone()
            .expect("a batch decodes only after its walk started")
    }

    /// Returns true while the walk runs or has answers that no batch merged.
    pub(super) fn busy(&self) -> bool {
        let state = self.state.lock().unwrap();
        (state.declared.is_some() && !state.ended) || !state.answers.is_empty()
    }

    /// Waits up to `timeout` for an answer while the walk runs and no answer is waiting.
    pub(super) fn wait(&self, timeout: Duration) {
        let state = self.state.lock().unwrap();
        let _waited = self
            .answered
            .wait_timeout_while(state, timeout, |state| {
                state.declared.is_some() && !state.ended && state.answers.is_empty()
            })
            .unwrap();
    }

    /// Merges the waiting answers into `program`.
    ///
    /// # Returns
    ///
    /// Returns true if the references of `program` changed, and notes for the user.
    pub(super) fn merge(&self, program: &mut Program) -> (bool, Vec<String>) {
        let mut state = self.state.lock().unwrap();
        let mut changed = false;
        let mut notes = Vec::new();

        for answer in std::mem::take(&mut state.answers) {
            if std::mem::take(&mut state.reset) {
                program.references = InstructionReferences::default();
                changed = true;
            }
            match answer {
                Ok(Answer::Provisional(references)) => {
                    changed |= !references.is_empty();
                    program.references.extend(references);
                }
                Ok(Answer::Complete(references)) => {
                    program.references = references;
                    changed = true;
                }
                Err(error) => notes.push(format!("References unavailable: {error}")),
            }
        }
        (changed, notes)
    }
}
