//! Messages for the `instructions` interface.

use serde::{Deserialize, Serialize};

/// Call of the `instructions` interface.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Call {
    Instructions {
        start: u64,
        limit: u32,
    },
    FunctionInstructions {
        entry: u64,
        start: u64,
        limit: u32,
    },
}

/// Answer to an `instructions` [`Call`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Return {
    Instructions(Vec<Instruction>),
}

/// Decoded machine instruction.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Instruction {
    pub address: u64,
    pub bytes: Vec<u8>,
    pub mnemonic: String,
    pub operands: String,
}
