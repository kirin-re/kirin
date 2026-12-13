//! Messages for the `functions` section.

use serde::{Deserialize, Serialize};
use std::ops::Range;

/// Call of the `functions` section.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Call {
    Functions { start: u64, limit: u32 },
    FunctionAt(u64),
    FunctionBlocks(u64),
}

/// Answer to a `functions` [`Call`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Return {
    Functions(Vec<Function>),
    Function(Option<Function>),
    Blocks(Vec<Range<u64>>),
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
