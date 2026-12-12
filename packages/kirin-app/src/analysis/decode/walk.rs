//! Reference walk of background decoding.
//!
//! A thread waits for the answers of the walk and adds the code of each answer to the code that
//! decoding uses. The references stay there until the next batch merges them into the program that
//! it publishes.
//!
//! The walk starts from the functions that the user created, from seeds, from functions found from
//! code pointers in data, and on a raw image from its entry. It starts again when those roots
//! change. A walk from more roots reuses the code of the walk that it replaces.

use crate::analysis::messages::error_text;
use kirin_analysis::{
    Cancellation, DecodeSession,
    references::{ReferenceWalk, WalkedCode},
};
use kirin_core::{
    note::{Failure, Note},
    program::{InstructionReferences, Program},
};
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

/// Answer of the walk.
///
/// A provisional answer contains the references found so far. A complete answer contains all of
/// them and ends the walk.
enum Answer {
    Provisional(Vec<kirin_core::program::InstructionReference>),
    Complete(InstructionReferences),
}

/// State of the current walk. It is protected by the mutex in `References`.
#[derive(Default)]
struct State {
    /// Addresses where the current walk started, in addition to the entries that the engine finds.
    /// It is `None` when no walk runs.
    declared: Option<Vec<u64>>,

    /// Number of walks started. A walk whose generation is no longer current drops its answers.
    generation: u64,

    /// Cancellation handle for the current walk.
    stop: Cancellation,

    /// If true, the current walk has ended with its complete answer or with a failure.
    ended: bool,

    /// Answers of the current walk that no batch has merged yet, in arrival order.
    answers: Vec<Result<Answer, Failure>>,

    /// Code that the current walk decoded. It is `None` before a walk starts.
    code: Option<Arc<RwLock<WalkedCode>>>,

    /// Function that decoding waits for. The current walk takes it up next.
    first: Option<u64>,

    /// Addresses of the instructions and jump tables that the walk added since the last batch took
    /// them.
    grown: Vec<u64>,

    /// If true, merges store the references of the current walk in the program.
    ///
    /// A program that already has these references, or that was only loaded, keeps its own
    /// references.
    publish: bool,

    /// If true, the next merge drops the references that the program had before this walk (e.g.
    /// those of an earlier walk).
    reset: bool,
}

impl References {
    /// Walks `program` from its entries and from `functions` on a thread, unless the current walk
    /// already starts from the same roots.
    ///
    /// `functions` are the functions that the walk cannot find by itself
    /// ([`kirin_analysis::references::roots`]).
    ///
    /// # Errors
    ///
    /// Returns an error if the engine input for `program` cannot be built. The memory map of a raw
    /// image is one such input.
    pub(super) fn start(
        self: &Arc<Self>,
        session: &DecodeSession,
        program: &Program,
        functions: &BTreeSet<u64>,
        cancel: &Cancellation,
    ) -> Result<(), String> {
        let declared = kirin_analysis::references::roots(program, functions);
        // A walk from more roots reaches all the code of the current walk so that code is
        // reused. A walk from fewer roots starts over.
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
        // The state cannot change meanwhile, because only the batch thread starts walks.
        let walk = session.reference_walk(program, &declared, cancel);

        let mut state = self.state.lock().unwrap();
        state.stop.cancel();
        state.stop = Cancellation::default();
        state.generation += 1;
        state.answers.clear();
        state.code = None;
        state.first = None;
        state.ended = true;
        // A walk that did not start clears its roots, so the next batch tries again.
        state.declared = None;
        let walk = walk.map_err(|error| error_text(&error))?;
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
    /// The request is sent with each call to `ReferenceWalk::next` until the walk has reached
    /// the function. The engine drops the request while the function is not queued. A function
    /// the walk has not found yet is therefore taken up only once it is queued.
    pub(super) fn prioritize(&self, start: u64) {
        self.state.lock().unwrap().first = Some(start);
    }

    /// Stops the current walk.
    pub(super) fn stop(&self) {
        let state = self.state.lock().unwrap();
        state.stop.cancel();
    }

    // Collects the answers of `walk` until the walk ends or fails, or until a newer walk
    // replaces it.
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
                    Failure::from(&error)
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

    /// Takes the addresses of the instructions and jump tables that the walk added since the
    /// previous call.
    ///
    /// Callers use these addresses to find functions that were decoded before the walk reached all
    /// of their code (e.g. code behind a jump table that the walk read later).
    pub(super) fn grown(&self) -> Vec<u64> {
        std::mem::take(&mut self.state.lock().unwrap().grown)
    }

    /// Returns a handle to the code that the current walk decoded.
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

    /// Returns `true` while the walk runs or while answers wait for a batch to merge them.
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
    /// Returns whether the references of `program` changed, together with any notes for the user.
    pub(super) fn merge(&self, program: &mut Program) -> (bool, Vec<Note>) {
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
                Err(failure) => notes.push(Note::ReferencesUnavailable { failure }),
            }
        }
        (changed, notes)
    }
}
