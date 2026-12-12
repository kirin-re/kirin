//! Imports and exports.
//!
//! The loader reads the imports and exports from the headers of a program image.
//!
//! It records only what the headers contain. Imports are matched to PLT stubs or thunks later,
//! during analysis.

use serde::{Deserialize, Serialize};

/// Linkage metadata that the loader reads from the headers of a program image.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Linkage {
    /// Imported symbols in their order in the image's headers.
    pub imports: Vec<Import>,

    /// Exported symbols sorted by address and then by name.
    pub exports: Vec<Export>,

    /// Start addresses of the functions that the engine marks as never returning.
    ///
    /// The import stub of `exit` is one example. The addresses are sorted and contain no
    /// duplicates.
    #[serde(default)]
    pub noreturn: Vec<u64>,

    /// Notes about the parts of the metadata that the loader could not read.
    #[serde(default)]
    pub notes: Vec<crate::note::Note>,
}

/// Symbol that code in the image uses from another module or library.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Import {
    /// Symbol name, or `#N` for a PE import by ordinal.
    pub name: String,

    /// Library that provides the symbol. It is `None` if the image does not specify one.
    #[serde(default)]
    pub library: Option<String>,
    /// Kind of the symbol (code or data). It is `Unknown` when the image does not record it.
    #[serde(default)]
    pub kind: SymbolKind,

    /// Address of the GOT or import address table entry that the loader fills in for this import.
    /// It is `None` if the address is unknown.
    #[serde(default)]
    pub slot: Option<u64>,

    /// Address of the stub through which code calls this import.
    ///
    /// Only some formats record stubs. Mach-O records them in the `__stubs` section. When this is
    /// `None`, the import is matched to a function with the same name if one exists.
    #[serde(default)]
    pub stub: Option<u64>,

    /// Address that the engine gives to an external symbol of a relocatable object.
    ///
    /// The symbol has no bytes in the image, so the engine places it at this synthetic address.
    #[serde(default)]
    pub address: Option<u64>,

    /// Function name as the engine spells it. It is `None` when that spelling is the same as
    /// `name`.
    ///
    /// The engine demangles the link name. For Mach-O images, the engine also drops the leading `_`
    /// from names that it does not demangle.
    #[serde(default)]
    pub demangled: Option<String>,
}

impl Import {
    /// Returns the engine spelling of the name if there is one, and `name` otherwise.
    pub fn display(&self) -> &str {
        self.demangled.as_deref().unwrap_or(&self.name)
    }
}

/// Symbol that the image exports to other modules.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Export {
    /// Link name of the symbol as it appears in the image.
    pub name: String,
    /// Address of the symbol in the image.
    pub address: u64,
    /// Kind of the symbol (code or data). It is `Unknown` when the image does not record it.
    #[serde(default)]
    pub kind: SymbolKind,

    /// Function name as the engine spells it. It is `None` when that spelling is the same as
    /// `name`.
    ///
    /// The engine demangles the link name. For Mach-O images, the engine also drops the leading `_`
    /// from names that it does not demangle.
    #[serde(default)]
    pub demangled: Option<String>,
}

impl Export {
    /// Returns the engine spelling of the name if there is one, and `name` otherwise.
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
