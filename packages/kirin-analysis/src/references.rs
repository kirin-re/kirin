//! Walks a program for the references of its instructions on a reference server.
//!
//! The engine walks every function reachable from the program's entries with Kuna's
//! reference walk, as `kuna xrefs` does. It answers with the references, instructions and
//! jump tables of each function as it finishes them.

use crate::{Cancellation, Result, engine::server};
use kirin_core::program::{
    InstructionReference, Program, ReferenceKind, WalkedInstruction, WalkedTable,
};
use kirin_engine_protocol::{Answer, Request, WalkedReferences};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
    path::Path,
    time::Duration,
};

/// Time the engine may take between two answers, which covers the load and the passes that
/// run after the last function.
const ANSWER: Duration = Duration::from_secs(600);

/// Reference walk of one program on its reference server.
pub struct ReferenceWalk {
    key: server::Key,
}

/// Answer of a reference walk.
#[derive(Debug)]
pub struct Walked {
    /// References of the functions walked since the previous answer, or every reference
    /// of the program if `complete`.
    ///
    /// The walk settles some references only after it walked every function, and on
    /// 32-bit ARM it can walk a function again with another start, so references of an
    /// answer that is not complete are provisional.
    pub references: Vec<InstructionReference>,

    /// If true, the walk ended.
    pub complete: bool,

    /// Entries of the functions walked since the previous answer.
    pub entries: Vec<u64>,

    /// Instructions decoded since the previous answer.
    pub instructions: Vec<WalkedInstruction>,

    /// Jump tables read since the previous answer.
    pub tables: Vec<WalkedTable>,
}

/// Code that a reference walk decoded so far, which decoding keeps.
#[derive(Debug, Default)]
pub struct WalkedCode {
    entries: BTreeSet<u64>,
    lengths: BTreeMap<u64, u32>,
    tables: BTreeMap<u64, Vec<u64>>,

    /// Targets and kinds of the references from each instruction, provisional until the
    /// walk ends.
    references: BTreeMap<u64, Vec<(u64, ReferenceKind)>>,
    ended: bool,
}

impl WalkedCode {
    /// Adds the code of an answer.
    ///
    /// Returns the addresses of the instructions and jump tables that `self` did not hold
    /// yet. After the answer that ends the walk, it also returns the instructions whose
    /// references that answer changed.
    pub fn add(&mut self, walked: &mut Walked) -> Vec<u64> {
        self.entries.extend(walked.entries.drain(..));
        let mut added = Vec::new();
        for instruction in walked.instructions.drain(..) {
            if self
                .lengths
                .insert(instruction.address, instruction.length)
                .is_none()
            {
                added.push(instruction.address);
            }
        }
        for table in walked.tables.drain(..) {
            if self.tables.get(&table.dispatch) != Some(&table.cases) {
                added.push(table.dispatch);
                self.tables.insert(table.dispatch, table.cases);
            }
        }
        // The answer that ends the walk holds every reference of the program. It also holds
        // the references the walk settles only at its end, such as the addresses that code
        // forms in registers, so the sources whose references changed count as added.
        let provisional = if walked.complete {
            Some(std::mem::take(&mut self.references))
        } else {
            None
        };
        for reference in &walked.references {
            self.references
                .entry(reference.source)
                .or_default()
                .push((reference.target, reference.kind));
        }
        if let Some(mut provisional) = provisional {
            for (source, references) in &mut self.references {
                references.sort_unstable();
                let earlier = provisional.get_mut(source).map(|earlier| {
                    earlier.sort_unstable();
                    earlier.as_slice()
                });
                if earlier != Some(references.as_slice()) {
                    added.push(*source);
                }
            }
        }
        self.ended |= walked.complete;
        added
    }

    /// Returns the code of `self` as the start of a walk from more roots.
    ///
    /// A walk from more roots decodes all the code that a walk from fewer roots decoded, so
    /// decoding can keep using this code while the new walk catches up.
    pub fn continued(&self) -> Self {
        WalkedCode {
            entries: self.entries.clone(),
            lengths: self.lengths.clone(),
            tables: self.tables.clone(),
            references: self.references.clone(),
            ended: false,
        }
    }

    /// Returns a copy of the code of `self` in `range`.
    ///
    /// A decode reads only the code of its range. Reading a copy lets it run without
    /// holding up the walk, which adds code while the decode waits for its engine.
    pub fn within(&self, range: Range<u64>) -> Self {
        WalkedCode {
            entries: self.entries.range(range.clone()).copied().collect(),
            lengths: self
                .lengths
                .range(range.clone())
                .map(|(address, length)| (*address, *length))
                .collect(),
            tables: self
                .tables
                .range(range.clone())
                .map(|(dispatch, cases)| (*dispatch, cases.clone()))
                .collect(),
            references: self
                .references
                .range(range)
                .map(|(source, references)| (*source, references.clone()))
                .collect(),
            ended: self.ended,
        }
    }

    /// Marks the walk as ended, also when it failed, so decoding stops waiting for it.
    pub fn end(&mut self) {
        self.ended = true;
    }

    /// Returns true if the walk decoded all the code it reaches from `start`.
    ///
    /// The walk decodes each instruction once and reports a function after its body, so
    /// once it walked `start` or an instruction there, everything reachable from it is known.
    pub fn ready(&self, start: u64) -> bool {
        self.ended || self.entries.contains(&start) || self.lengths.contains_key(&start)
    }

    /// Returns the address and length of each instruction the walk decoded in `range`.
    pub fn instructions(&self, range: Range<u64>) -> impl Iterator<Item = (u64, u32)> + '_ {
        self.lengths
            .range(range)
            .map(|(address, length)| (*address, *length))
    }

    /// Returns the function entries the walk walked.
    pub fn entries(&self) -> impl Iterator<Item = u64> + '_ {
        self.entries.iter().copied()
    }

    /// Returns the cases of the jump table the walk read at `dispatch`.
    pub fn table(&self, dispatch: u64) -> Option<&[u64]> {
        self.tables.get(&dispatch).map(Vec::as_slice)
    }

    /// Returns the target and kind of each reference the walk found from `source`.
    pub fn references(&self, source: u64) -> &[(u64, ReferenceKind)] {
        self.references.get(&source).map_or(&[], Vec::as_slice)
    }
}

/// Returns the addresses a reference walk of `program` starts from besides the entries the
/// engine finds.
///
/// They are the functions in `declared`, the seeds of `program`, and the entry the analysis
/// options give a raw image, which holds no entries of its own. `declared` holds the
/// functions that the walk cannot find by itself, such as those the user created.
///
/// Functions that the walk finds, such as call targets, are never roots, so finding them
/// does not start the walk again. The roots are in ascending order.
pub fn roots(program: &Program, declared: &BTreeSet<u64>) -> Vec<u64> {
    let mut roots = declared.clone();
    roots.extend(program.seeds.keys());
    roots.extend(program.raw_entry());
    roots.into_iter().collect()
}

impl crate::Engine {
    /// Returns the reference walk of `program` from `roots`, on a reference server that
    /// reads `source`. The walk starts with the first call to [`ReferenceWalk::next`].
    ///
    /// # Errors
    ///
    /// Returns an error if the memory map of a raw image cannot be built.
    pub(crate) fn reference_walk(
        &self,
        source: &Path,
        program: &Program,
        roots: &[u64],
        cancel: &Cancellation,
    ) -> Result<ReferenceWalk> {
        let mut input = crate::engine::input::for_program(source, program, cancel)?;
        crate::decode::isa::without_discovery(program, &mut input);
        input.functions = roots.to_vec();
        Ok(ReferenceWalk {
            key: server::Key {
                image: program.image.clone(),
                executable: self.executable.clone(),
                input,
                purpose: kirin_engine_protocol::Purpose::References {
                    peripherals: program
                        .peripheral_registers
                        .iter()
                        .map(|register| register.address..register.address + register.size)
                        .collect(),
                },
            },
        })
    }

    /// Walks `program` from its entries and from `roots` to the end, and returns the code
    /// the walk decoded.
    ///
    /// # Errors
    ///
    /// Returns the failure of the walk, or `Error::Cancelled`.
    pub(crate) fn walked_code(
        &self,
        source: &Path,
        program: &Program,
        roots: &[u64],
        cancel: &Cancellation,
    ) -> Result<WalkedCode> {
        let walk = self.reference_walk(source, program, roots, cancel)?;
        let mut code = WalkedCode::default();
        loop {
            code.add(&mut walk.next(None, cancel)?);
            if code.ended {
                return Ok(code);
            }
        }
    }
}

impl ReferenceWalk {
    /// Returns what the walk found since the previous call.
    ///
    /// Waits until the walk finishes another function, or ends. The walk takes up the
    /// function at `first` next if it has not walked it yet and knows it as an entry.
    ///
    /// # Errors
    ///
    /// Returns the engine's failure. A walk that already ended answers with an error, or
    /// starts over if its server has stopped, so callers stop at the complete answer.
    pub fn next(&self, first: Option<u64>, cancel: &Cancellation) -> Result<Walked> {
        // A walk runs once on its server. Once the walk ends, fails or is abandoned, the
        // server goes, so that a later walk with the same key starts over.
        let answer = match server::ask(
            &self.key,
            Request::References { first },
            cancel,
            ANSWER,
            true,
        ) {
            Ok((answer, _)) => answer,
            Err(error) => {
                server::stop(&self.key);
                return Err(error);
            }
        };
        let Answer::References(WalkedReferences {
            references,
            complete,
            entries,
            instructions,
            tables,
        }) = answer
        else {
            return Err(crate::engine::unexpected());
        };
        if complete {
            server::stop(&self.key);
        }
        Ok(Walked {
            references,
            complete,
            entries,
            instructions,
            tables,
        })
    }
}
