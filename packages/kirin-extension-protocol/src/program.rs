//! Messages for the `program` interface.

use crate::common::CallError;
use serde::{Deserialize, Serialize};
use std::ops::Range;

/// Call of the `program` interface.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Call {
    Info,
    Regions,
    ReadBytes(Range<u64>),
    Name(u64),
}

/// Answer to a `program` [`Call`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Return {
    Info(ProgramInfo),
    Regions(Vec<Region>),
    Bytes(Result<Vec<u8>, CallError>),
    Name(Option<String>),
}

/// Facts about the loaded program.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgramInfo {
    pub name: String,
    pub architecture: String,
    pub language: Option<String>,
    pub pointer_size: u8,
    pub big_endian: bool,
    pub entry: u64,
}

/// Mapped region of memory.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Region {
    pub name: String,
    pub range: Range<u64>,
    pub readable: bool,
    pub writable: bool,
    pub executable: bool,
}
