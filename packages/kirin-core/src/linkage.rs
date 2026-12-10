//! Imports and exports recorded in loader metadata.
//!
//! This module captures only what the headers of the binary declare. Mapping imports
//! to PLT stubs or thunks happens later, during analysis.

use serde::{Deserialize, Serialize};

/// Imported and exported symbols declared in loader metadata.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Linkage {
    /// Imported symbols in the order listed by the image.
    pub imports: Vec<Import>,

    /// Exported symbols sorted by address, then name.
    pub exports: Vec<Export>,

    /// Starts of the functions that the engine knows never return, such as the import stub
    /// of `exit`, sorted.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub noreturn: Vec<u64>,

    /// Diagnostics recorded when linkage metadata could not be read completely.
    #[serde(default)]
    pub notes: Vec<String>,
}

/// Symbol imported from an external module or library.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Import {
    /// Symbol name, or `#N` for a PE import by ordinal.
    pub name: String,

    /// Module expected to provide this symbol, if specified by the image.
    #[serde(default)]
    pub library: Option<String>,
    #[serde(default)]
    pub kind: SymbolKind,

    /// Address of the loader-populated slot (GOT or import address table entry), if known.
    #[serde(default)]
    pub slot: Option<u64>,

    /// Address of the stub through which code calls this import, if the image says.
    ///
    /// Only some formats record it, such as Mach-O `__stubs`. When `None`, callers find
    /// the stub as the function named after the import.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stub: Option<u64>,

    /// Synthetic address assigned by the engine when an external symbol has no bytes
    /// in the image, such as an import of a relocatable object.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<u64>,

    /// Function name as the engine spells it, if that differs from `name`.
    ///
    /// The engine name is demangled with `kuna demangle` and drops the leading `_` of
    /// Mach-O symbols.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub demangled: Option<String>,
}

impl Import {
    /// Returns the name to display, which is the engine spelling of function names.
    pub fn display(&self) -> &str {
        self.demangled.as_deref().unwrap_or(&self.name)
    }
}

/// Symbol exported by the image.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Export {
    pub name: String,
    pub address: u64,
    #[serde(default)]
    pub kind: SymbolKind,

    /// Function name as the engine spells it, if that differs from `name`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub demangled: Option<String>,
}

impl Export {
    /// Returns the name to display, which is the engine spelling of function names.
    pub fn display(&self) -> &str {
        self.demangled.as_deref().unwrap_or(&self.name)
    }
}

/// Classification of an imported or exported symbol.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SymbolKind {
    Function,
    Data,

    /// The image does not record the kind.
    #[default]
    Unknown,
}
