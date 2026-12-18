//! Messages for the `functions` interface.

use crate::common::CallError;
use serde::{Deserialize, Serialize};
use std::ops::Range;

/// Call of the `functions` interface.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Call {
    Functions {
        start: u64,
        limit: u32,
    },
    FunctionAt(u64),
    FunctionBlocks(u64),
    Signature(u64),
    IsNoreturn(u64),
    Callers(u64),
    Callees(u64),
    CreateFunction {
        entry: u64,
        end: Option<u64>,
        name: Option<String>,
    },
    DeleteFunction(u64),
    SetSignature {
        entry: u64,
        prototype: String,
    },
    SetNoreturn {
        entry: u64,
        noreturn: bool,
    },
}

/// Answer to a `functions` [`Call`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Return {
    Functions(Vec<Function>),
    Function(Option<Function>),
    Blocks(Vec<Range<u64>>),
    Signature(Option<String>),
    IsNoreturn(Option<bool>),
    Addresses(Vec<u64>),
    Edited(Result<(), CallError>),
}

/// Function as extensions see it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Function {
    pub entry: u64,
    /// Name shown in the listing, including the user's rename.
    pub name: String,
    pub extent: Range<u64>,
    pub noreturn: bool,
}
