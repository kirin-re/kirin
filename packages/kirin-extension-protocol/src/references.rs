//! Messages for the `references` interface.

use kirin_core::program::ReferenceKind;
use serde::{Deserialize, Serialize};

/// Call of the `references` interface.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Call {
    ReferencesTo {
        target: u64,
        start: u64,
        limit: u32,
    },
    ReferencesFrom(u64),
}

/// Answer to a `references` [`Call`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Return {
    References(Vec<Reference>),
}

/// Reference from an instruction or data item to an address.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reference {
    pub source: u64,
    pub target: u64,
    pub kind: ReferenceKind,
}
