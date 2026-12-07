//! What the engine loads for a program.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Program the engine loads, and how it loads it.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Input {
    /// File the engine loads.
    ///
    /// With a memory map, this is a file one of its regions reads, and only names the
    /// program.
    pub file: PathBuf,

    /// Selector of the archive member to load, `name` or `name#K`.
    pub member: Option<String>,

    /// Regions loaded in place of the file.
    pub memory_map: Option<MemoryMap>,

    /// Instruction set of a 32-bit ARM program: `arm` or `thumb`.
    pub isa: Option<String>,

    /// Engine `--mode` preset.
    pub mode: Option<String>,

    /// Engine options, as names and values (`dwarf`, `off`).
    pub options: Vec<(String, String)>,

    /// Function starts the load treats as declared functions.
    pub functions: Vec<u64>,
}

impl Input {
    /// Returns the input that loads `file` with the engine defaults.
    pub fn file(file: impl Into<PathBuf>) -> Self {
        Input {
            file: file.into(),
            member: None,
            memory_map: None,
            isa: None,
            mode: None,
            options: Vec::new(),
            functions: Vec::new(),
        }
    }
}

/// Headerless image described as regions of memory.
///
/// Without declared functions, the engine discovers nothing in a memory map.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MemoryMap {
    /// SLEIGH language id, such as `ARM:LE:32:Cortex:default`.
    pub target: String,

    /// Instruction set of a 32-bit ARM target: `arm` or `thumb`.
    pub isa: Option<String>,
    pub regions: Vec<Region>,
}

/// Region of a [`MemoryMap`].
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Region {
    pub address: u64,
    pub backing: Backing,
    pub write: bool,
    pub execute: bool,
}

/// Contents of a [`Region`].
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Backing {
    /// `length` bytes of `path`, from `offset`.
    File {
        path: PathBuf,
        offset: u64,
        length: u64,
    },

    /// `length` bytes of unknown memory. Volatile memory, such as device registers, is
    /// never read as constant.
    Zero { length: u64, volatile: bool },
}
