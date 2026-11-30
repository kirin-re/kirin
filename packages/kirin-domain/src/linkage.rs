//! What an image takes from other modules and offers to them, as its loader
//! metadata records it. Loader facts only: which code reaches an import (a
//! PLT stub, an import thunk) is decided where analysis is composed.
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
    /// Where references to it point when the image gives it an address but
    /// no bytes: a relocatable object's external symbols, which the engine
    /// places after the object's sections.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Export {
    pub name: String,
    pub address: u64,
    #[serde(default)]
    pub kind: SymbolKind,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SymbolKind {
    Function,
    Data,
    /// The image does not say.
    #[default]
    Unknown,
}
