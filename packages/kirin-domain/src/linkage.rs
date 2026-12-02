//! Imports and exports recorded in loader metadata.
//!
//! This captures only what the binary's headers declare; mapping imports to
//! PLT stubs or thunks happens later during analysis.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Linkage {
    /// In the order the image lists them.
    pub imports: Vec<Import>,
    /// Sorted by address, then name.
    pub exports: Vec<Export>,
    /// Where linkage could not be read completely.
    #[serde(default)]
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Import {
    /// The symbol name, or `#N` for a PE import by ordinal.
    pub name: String,
    /// The module expected to provide it, when the image says.
    #[serde(default)]
    pub library: Option<String>,
    #[serde(default)]
    pub kind: SymbolKind,
    /// The word the loader fills with its address (a GOT or import address
    /// table slot), when known.
    #[serde(default)]
    pub slot: Option<u64>,
    /// The stub code calls it through, when the image says which (Mach-O
    /// `__stubs`); otherwise a stub is found by the function named after it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stub: Option<u64>,
    /// Synthetic address assigned by the engine when an external symbol has no
    /// bytes in the image (e.g. relocatable object imports).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<u64>,
    /// `name` as the engine names functions, when that differs: demangled
    /// (`kuna demangle`), and without Mach-O's leading `_`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub demangled: Option<String>,
}

impl Import {
    /// The name to show: as the engine names functions.
    pub fn display(&self) -> &str {
        self.demangled.as_deref().unwrap_or(&self.name)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Export {
    pub name: String,
    pub address: u64,
    #[serde(default)]
    pub kind: SymbolKind,
    /// `name` as the engine names functions, when that differs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub demangled: Option<String>,
}

impl Export {
    /// The name to show: as the engine names functions.
    pub fn display(&self) -> &str {
        self.demangled.as_deref().unwrap_or(&self.name)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SymbolKind {
    Function,
    Data,
    /// The image does not say.
    #[default]
    Unknown,
}
