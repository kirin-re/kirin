//! References of instructions, as the engine's reference walk finds them.
//!
//! The walk answers function by function, so the references are kept in shared chunks:
//! cloning a program snapshot copies only the chunk handles.

use super::ReferenceKind;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// Reference from an instruction to an address.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct InstructionReference {
    /// Address of the referring instruction.
    pub source: u64,
    pub target: u64,

    /// One of `Call`, `Branch`, `Read`, `Write` or `Address`.
    pub kind: ReferenceKind,
}

/// Instruction that the engine's reference walk decoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WalkedInstruction {
    pub address: u64,
    pub length: u32,
}

/// Jump table that the engine's reference walk read at a computed jump.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WalkedTable {
    /// Address of the computed jump.
    pub dispatch: u64,
    pub cases: Vec<u64>,
}

/// References the engine's reference walk found in a program.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct InstructionReferences {
    chunks: Vec<Arc<[InstructionReference]>>,

    /// If true, the walk ended and the references are its complete answer.
    ///
    /// Until then they are the provisional references of the functions walked so far.
    complete: bool,

    /// Functions the user created, from which the walk started beside the program entries.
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

    /// Returns true if the walk ended and these are its complete answer.
    pub fn is_complete(&self) -> bool {
        self.complete
    }

    /// Returns the functions the user created, from which the complete walk also started.
    pub fn declared(&self) -> &[u64] {
        &self.declared
    }

    /// Adds provisional references of more walked functions.
    pub fn extend(&mut self, references: Vec<InstructionReference>) {
        if !references.is_empty() {
            self.chunks.push(references.into());
        }
    }

    /// Returns every reference, in the order the walk answered with them.
    pub fn iter(&self) -> impl Iterator<Item = &InstructionReference> {
        self.chunks.iter().flat_map(|chunk| chunk.iter())
    }

    /// Returns the number of references, including duplicates from repeated answers.
    pub fn len(&self) -> usize {
        self.chunks.iter().map(|chunk| chunk.len()).sum()
    }

    /// Returns true if there are no references.
    pub fn is_empty(&self) -> bool {
        self.chunks.iter().all(|chunk| chunk.is_empty())
    }
}
