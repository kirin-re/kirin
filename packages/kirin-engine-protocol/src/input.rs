//! Description of a program for the engine to load.
//!
//! The description is an [`Input`].

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Everything the engine needs to load a program.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Input {
    /// File that the engine loads.
    ///
    /// When `memory_map` is set, the engine uses this path only as the program's identity; the
    /// bytes come from the map's region files.
    pub file: PathBuf,

    /// Selector of the archive member to load, which is `name` or `name#K`.
    pub member: Option<String>,

    /// Regions to map in place of the file.
    pub memory_map: Option<MemoryMap>,

    /// Edited primary-space regions to layer over a loaded container image during decompilation.
    ///
    /// When set, the engine still loads symbols, debug info, imports, and ABI metadata from the
    /// container file, while byte reads, segments, and readonly ranges come from these regions.
    pub memory_overrides: Option<Vec<Region>>,

    /// Instruction set of a 32-bit ARM program, which is `arm` or `thumb`.
    ///
    /// It applies to both the file and memory map.
    pub isa: Option<String>,

    /// Preset for the engine's `--mode` flag.
    pub mode: Option<String>,

    /// Engine options as `(name, value)` pairs, such as `("dwarf", "off")`.
    pub options: Vec<(String, String)>,

    /// Addresses to load as the starts of declared functions.
    pub functions: Vec<u64>,
}

impl Input {
    /// Returns an `Input` that loads `file` with default engine settings.
    pub fn file(file: impl Into<PathBuf>) -> Self {
        Input {
            file: file.into(),
            member: None,
            memory_map: None,
            memory_overrides: None,
            isa: None,
            mode: None,
            options: Vec::new(),
            functions: Vec::new(),
        }
    }
}

/// Image without a header, described as regions of memory.
///
/// Kuna needs an entry to load a memory map. Without declared functions, the engine uses the
/// start of the first executable region as that entry and drops it after the load, so no
/// functions are discovered.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MemoryMap {
    /// SLEIGH language ID of the image, such as `ARM:LE:32:Cortex:default`.
    pub target: String,
    /// Regions that make up the image.
    pub regions: Vec<Region>,
}

/// Region of a [`MemoryMap`].
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Region {
    /// Starting address of the region.
    pub address: u64,
    /// Source of the region's bytes.
    pub backing: Backing,
    /// If true, the program may write to the region.
    pub write: bool,
    /// If true, the region is executable.
    pub execute: bool,
}

/// Contents of a [`Region`].
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Backing {
    /// Bytes read from a range of a file.
    File {
        /// File that contains the bytes.
        path: PathBuf,
        /// Offset of the first byte in `path`.
        offset: u64,
        /// Number of bytes to read.
        length: u64,
    },

    /// `length` bytes filled with zeros.
    ///
    /// If `volatile` is true, the region is device memory, such as peripheral registers, and
    /// its values are never treated as constants.
    Zero { length: u64, volatile: bool },
}
