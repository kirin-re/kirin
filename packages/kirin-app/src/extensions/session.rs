//! Answers to the calls of one extension run.
//!
//! A [`Session`] answers from the program snapshot and the knowledge snapshot of the moment the
//! command started. Edits go into a [`Batch`], and the session reads its own batch first, so the
//! extension sees its edits before they are committed.

use crate::{
    knowledge::{Batch, Knowledge, Property},
    references::Index,
    symbols,
};
use kirin_core::program::Program;
use kirin_extension_protocol::{
    AnnotationKind, Call, CallError, Function, Instruction, Permission, ProgramInfo, Reference,
    Region, Return,
};
use kirin_project::Origin;

/// Most items one call returns. A page can be shorter than the limit the extension asks for.
const PAGE: u32 = 4096;

/// Longest range that one `ReadBytes` call reads.
const MOST_BYTES: u64 = 16 << 20;

/// State of one extension run: the snapshots it reads and the edits it has made.
pub struct Session<'a> {
    program: &'a Program,
    references: &'a Index,
    knowledge: &'a Knowledge,
    granted: &'a [Permission],
    batch: Batch,
}

impl<'a> Session<'a> {
    /// Creates a session of the extension `extension` (its ID) with the permissions in `granted`.
    pub fn new(
        program: &'a Program,
        references: &'a Index,
        knowledge: &'a Knowledge,
        extension: &str,
        granted: &'a [Permission],
    ) -> Self {
        Self {
            program,
            references,
            knowledge,
            granted,
            batch: Batch::new(Origin::Extension(extension.to_owned())),
        }
    }

    /// Returns the edits that the run has made.
    pub fn into_batch(self) -> Batch {
        self.batch
    }

    /// Answers `call`.
    pub fn answer(&mut self, call: Call) -> Return {
        let program = self.program;
        match call {
            Call::Info => Return::Info(ProgramInfo {
                name: program.name.clone(),
                architecture: program.architecture.clone(),
                language: program.language.clone(),
                pointer_size: program.layout.pointer_bytes,
                big_endian: program.layout.big_endian,
                entry: program.entry,
            }),
            Call::Regions => Return::Regions(
                program
                    .regions
                    .iter()
                    .map(|region| Region {
                        name: region.name.clone(),
                        range: region.start..region.start.saturating_add(region.length),
                        readable: region.readable,
                        writable: region.writable,
                        executable: region.executable,
                    })
                    .collect(),
            ),
            Call::Functions { start, limit } => {
                let functions = &program.functions;
                let mut entry = functions
                    .starting_at(start)
                    .map(|function| function.start)
                    .or_else(|| functions.next_start(start));
                let mut page = Vec::new();
                while let Some(address) = entry
                    && page.len() < limit.min(PAGE) as usize
                {
                    let function = functions.starting_at(address).expect("a function start");
                    page.push(self.function(function));
                    entry = functions.next_start(address);
                }
                Return::Functions(page)
            }
            Call::FunctionAt(address) => {
                Return::Function(program.function_at(address).map(|f| self.function(f)))
            }
            Call::Instructions { start, limit } => {
                let instructions = &program.instructions;
                let first = instructions.partition_point(|i| i.address < start);
                Return::Instructions(
                    instructions[first..]
                        .iter()
                        .take(limit.min(PAGE) as usize)
                        .map(|instruction| Instruction {
                            address: instruction.address,
                            bytes: instruction.bytes.as_slice().to_vec(),
                            mnemonic: instruction.mnemonic.to_string(),
                            operands: instruction.operands.to_string(),
                        })
                        .collect(),
                )
            }
            Call::ReadBytes(range) => Return::Bytes(if range.end < range.start {
                Err(CallError::Invalid(tr!("extension-range-reversed")))
            } else if range.end - range.start > MOST_BYTES {
                Err(CallError::Invalid(tr!("extension-range-too-long")))
            } else {
                program
                    .read(range)
                    .ok_or_else(|| CallError::Invalid(tr!("address-not-mapped-here")))
            }),
            Call::Name(address) => Return::Text(self.name(address)),
            Call::Annotation(address, kind) => {
                let location = program.location(address);
                let property = property(kind);
                let value = match self.batch.value(&location, property) {
                    Some(staged) => staged,
                    None => self.knowledge.value(&location, property),
                };
                Return::Text(value.map(str::to_owned))
            }
            Call::ReferencesTo { target, limit } => Return::References(
                self.references
                    .incoming(target)
                    .iter()
                    .take(limit.min(PAGE) as usize)
                    .map(reference)
                    .collect(),
            ),
            Call::ReferencesFrom(source) => Return::References(
                self.references
                    .containing(source)
                    .iter()
                    .map(reference)
                    .collect(),
            ),
            Call::SetAnnotation {
                address,
                kind,
                value,
            } => Return::Edited(if self.granted.contains(&Permission::EditProject) {
                self.knowledge
                    .batch_annotation(
                        &mut self.batch,
                        program,
                        program.location(address),
                        property(kind),
                        value,
                    )
                    .map_err(CallError::Invalid)
            } else {
                Err(CallError::Denied(Permission::EditProject))
            }),
        }
    }

    // Returns the name of `address`, with the names of this run applied.
    fn name(&self, address: u64) -> Option<String> {
        let location = self.program.location(address);
        match self.batch.value(&location, Property::Name) {
            Some(Some(name)) => Some(name.to_owned()),
            // The run removed the user's name, so the analysis name shows again.
            Some(None) => symbols::name(self.program, None, address).map(str::to_owned),
            None => symbols::name(self.program, Some(self.knowledge), address).map(str::to_owned),
        }
    }

    fn function(&self, function: &kirin_core::program::Function) -> Function {
        Function {
            entry: function.start,
            name: self
                .name(function.start)
                .unwrap_or_else(|| function.name.clone()),
            extent: function.start..function.end,
            noreturn: function.noreturn,
        }
    }
}

fn property(kind: AnnotationKind) -> Property {
    match kind {
        AnnotationKind::Name => Property::Name,
        AnnotationKind::Comment => Property::Comment,
        AnnotationKind::FunctionComment => Property::FunctionComment,
    }
}

fn reference(reference: &crate::references::Reference) -> Reference {
    Reference {
        source: reference.source,
        target: reference.target,
        kind: reference.kind,
    }
}
