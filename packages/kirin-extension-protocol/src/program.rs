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
    Imports,
    Exports,
    Strings { start: u64, limit: u32 },
    Peripherals,
}

/// Answer to a `program` [`Call`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Return {
    Info(ProgramInfo),
    Regions(Vec<Region>),
    Bytes(Result<Vec<u8>, CallError>),
    Name(Option<String>),
    Imports(Vec<Import>),
    Exports(Vec<Export>),
    Strings(Vec<StringItem>),
    Peripherals(Vec<PeripheralRegister>),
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

/// Category of an imported or exported symbol.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SymbolKind {
    Function,
    Data,
    Unknown,
}

/// Imported symbol from another module or library.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Import {
    pub name: String,
    pub demangled: Option<String>,
    pub library: Option<String>,
    pub kind: SymbolKind,
    /// Primary reachable address (resolved stub, GOT/IAT slot, or synthetic external address).
    pub address: Option<u64>,
    pub slot: Option<u64>,
    pub stub: Option<u64>,
}

/// Exported symbol provided by the image.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Export {
    pub name: String,
    pub demangled: Option<String>,
    pub address: u64,
    pub kind: SymbolKind,
}

/// Defined string in the program.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StringItem {
    pub address: u64,
    pub length: u64,
    pub encoding: String,
    pub text: String,
    pub label: String,
    pub region: String,
    pub references: u32,
}

/// Memory-mapped peripheral register (for embedded/firmware images).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeripheralRegister {
    pub name: String,
    pub address: u64,
    pub size: u64,
}
