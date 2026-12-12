//! Imports and exports that a program image declares in its loader metadata.
//!
//! The loader records only what the headers of the binary declare. Matching imports to PLT stubs
//! or thunks happens later, during analysis.

use serde::{Deserialize, Serialize};

/// Linkage metadata that the loader reads from the headers of a program image.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Linkage {
    /// Imported symbols in the order listed by the image.
    pub imports: Vec<Import>,

    /// Exported symbols in order of address, then name.
    pub exports: Vec<Export>,

    /// Start addresses of the functions that the engine marks as never returning, such as the
    /// import stub of `exit`.
    ///
    /// The addresses are sorted and contain no duplicates.
    #[serde(default)]
    pub noreturn: Vec<u64>,

    /// Messages for the parts of the metadata that the loader could not read.
    #[serde(default)]
    pub notes: Vec<String>,
}

/// Symbol that code in the image uses from another module or library.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Import {
    /// Symbol name, or `#N` for a PE import by ordinal.
    pub name: String,

    /// Module expected to provide this symbol, if specified by the image.
    #[serde(default)]
    pub library: Option<String>,
    /// Kind of the symbol (code or data). It is `Unknown` when the image does not record it.
    #[serde(default)]
    pub kind: SymbolKind,

    /// Address of the loader-populated slot (GOT or import address table entry), if known.
    #[serde(default)]
    pub slot: Option<u64>,

    /// Address of the stub through which code calls this import, if the image has one.
    ///
    /// Only some formats record it, such as Mach-O `__stubs`. When `None`, the import is matched
    /// to the function with the same name, if there is one.
    #[serde(default)]
    pub stub: Option<u64>,

    /// Address that the engine gives to an external symbol of a relocatable object.
    ///
    /// The symbol has no bytes in the image, so the engine places it at this synthetic address.
    #[serde(default)]
    pub address: Option<u64>,

    /// Function name as the engine spells it, if that differs from `name`.
    ///
    /// The engine demangles the link name. For Mach-O images, it drops the leading `_` from names
    /// that it does not demangle.
    #[serde(default)]
    pub demangled: Option<String>,
}

impl Import {
    /// Returns the name to show: the engine spelling if there is one, or `name` otherwise.
    pub fn display(&self) -> &str {
        self.demangled.as_deref().unwrap_or(&self.name)
    }
}

/// Symbol that the image exports to other modules.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Export {
    /// Link name of the symbol, as the image spells it.
    pub name: String,
    /// Address of the symbol in the image.
    pub address: u64,
    /// Kind of the symbol (code or data). It is `Unknown` when the image does not record it.
    #[serde(default)]
    pub kind: SymbolKind,

    /// Function name as the engine spells it, if that differs from `name`.
    ///
    /// The engine demangles the link name. For Mach-O images, it drops the leading `_` from names
    /// that it does not demangle.
    #[serde(default)]
    pub demangled: Option<String>,
}

impl Export {
    /// Returns the name to show: the engine spelling if there is one, or `name` otherwise.
    pub fn display(&self) -> &str {
        self.demangled.as_deref().unwrap_or(&self.name)
    }
}

/// Kind of an imported or exported symbol.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SymbolKind {
    /// The symbol refers to code.
    Function,
    /// The symbol refers to data.
    Data,

    /// The image does not record the kind.
    #[default]
    Unknown,
}
