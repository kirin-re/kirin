//! References of instructions, as the engine's reference walk finds them.
//!
//! The walk reports references one function at a time, and each report is stored as a shared
//! chunk. Cloning a program snapshot copies only the chunk handles.

use super::ReferenceKind;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// Reference from an instruction to an address.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct InstructionReference {
    /// Address of the referring instruction.
    pub source: u64,
    /// Address the reference points to.
    pub target: u64,

    /// One of `Call`, `Branch`, `Read`, `Write`, or `Address`.
    pub kind: ReferenceKind,
}

/// Instruction that the engine's reference walk decoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WalkedInstruction {
    /// Address of the instruction.
    pub address: u64,
    /// Length of the instruction in bytes.
    pub length: u32,
}

/// Jump table that the engine's reference walk read at a computed jump.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WalkedTable {
    /// Address of the computed jump.
    pub dispatch: u64,
    /// Destinations of the table's cases.
    pub cases: Vec<u64>,
}

/// References in a program that the engine's reference walk found.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct InstructionReferences {
    chunks: Vec<Arc<[InstructionReference]>>,

    /// If true, the walk has finished, so the references are complete.
    ///
    /// Until then, the references are provisional and cover only the functions walked so far.
    complete: bool,

    /// Functions the user created. The walk starts from these as well as from the program entries.
    declared: Vec<u64>,
}

impl InstructionReferences {
    /// Creates the complete references of a walk that also started from `declared`.
    pub fn complete(references: Vec<InstructionReference>, declared: Vec<u64>) -> Self {
        Self {
            chunks: vec![references.into()],
            complete: true,
            declared,
        }
    }

    /// Returns `true` if the walk has finished, so the references are complete.
    pub fn is_complete(&self) -> bool {
        self.complete
    }

    /// Returns the functions the user created, from which the walk started.
    pub fn declared(&self) -> &[u64] {
        &self.declared
    }

    /// Appends the provisional references of more walked functions.
    ///
    /// An empty list leaves the references unchanged.
    pub fn extend(&mut self, references: Vec<InstructionReference>) {
        if !references.is_empty() {
            self.chunks.push(references.into());
        }
    }

    /// Returns every reference, in the order the walk reported them.
    pub fn iter(&self) -> impl Iterator<Item = &InstructionReference> {
        self.chunks.iter().flat_map(|chunk| chunk.iter())
    }

    /// Returns the number of references, including duplicates from repeated reports.
    pub fn len(&self) -> usize {
        self.chunks.iter().map(|chunk| chunk.len()).sum()
    }

    /// Returns `true` if there are no references.
    pub fn is_empty(&self) -> bool {
        self.chunks.iter().all(|chunk| chunk.is_empty())
    }
}
