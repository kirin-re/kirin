//! Project persistence and revision-checked user knowledge.
//!
//! A `.kirin` project is a SQLite database (`application_id = KIRN`,
//! `user_version = 2`) managed through [`Store`]. It stores durable user edits
//! (renames, comments, types, and embedded source files) with undo/redo
//! transactions, separate from replaceable analysis snapshots and UI layouts.
//! [`Project`] is an in-memory snapshot materialized from a store.

mod store;

pub use store::{Error, Result, Store};

use kirin_core::Location;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Current project database schema version (`user_version` pragma).
pub const PROJECT_VERSION: u32 = 2;

/// Provenance of a project assertion.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Origin {
    User,
    Extension(String),
    Imported(String),
}

/// User or extension fact recorded at a location and property key.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Assertion {
    pub value: String,
    pub origin: Origin,
}

/// Composite key identifying an assertion in a project.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct AssertionKey {
    pub location: Location,
    pub property: String,
}

/// Single assertion mutation within a [`Transaction`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Change {
    pub key: AssertionKey,
    pub before: Option<Assertion>,
    pub after: Option<Assertion>,
}

/// Atomic undoable group of assertion changes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Transaction {
    pub label: String,
    pub changes: Vec<Change>,
}

/// Identity and loader metadata for a binary image stored in a project.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ImageIdentity {
    pub id: String,
    pub original_path: String,
    pub sha256: String,
    pub processor: String,
    pub processor_version: String,
    pub abi: String,

    /// Source file that this image's loader interpretation reads from.
    #[serde(default)]
    pub primary_source: Option<String>,
}

/// Metadata for an embedded source file (`id` is `sha256:<hex>` of its contents).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceFile {
    pub id: String,
    pub name: String,

    /// Original path when added (used only as a hint for relinking).
    pub original_path: String,
    pub size: u64,
}

/// Versioned JSON payload stored for an extension namespace.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ExtensionData {
    pub schema: u32,
    pub value: serde_json::Value,
}

/// In-memory snapshot of a project database materialized from a [`Store`].
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Project {
    pub schema: u32,
    pub revision: u64,
    pub images: Vec<ImageIdentity>,
    #[serde(default)]
    pub sources: Vec<SourceFile>,
    // Store::snapshot orders these by key. Deserialization keeps the same
    // invariant so rendering can look up annotations without scanning a project.
    #[serde(deserialize_with = "read_assertions")]
    assertions: Vec<(AssertionKey, Assertion)>,
    undo: Vec<Transaction>,
    redo: Vec<Transaction>,
    pub extensions: BTreeMap<String, ExtensionData>,
}

impl Default for Project {
    fn default() -> Self {
        Self {
            schema: PROJECT_VERSION,
            revision: 0,
            images: vec![],
            sources: vec![],
            assertions: vec![],
            undo: vec![],
            redo: vec![],
            extensions: BTreeMap::new(),
        }
    }
}

impl Project {
    /// Iterates over all assertions in sorted key order.
    pub fn assertions(&self) -> impl Iterator<Item = (&AssertionKey, &Assertion)> {
        self.assertions.iter().map(|(key, value)| (key, value))
    }

    /// Looks up an assertion by exact `key` using binary search.
    pub fn assertion(&self, key: &AssertionKey) -> Option<&Assertion> {
        self.assertions
            .binary_search_by(|(candidate, _)| candidate.cmp(key))
            .ok()
            .map(|index| &self.assertions[index].1)
    }

    /// Returns the label of the next transaction that would be undone.
    pub fn undo_label(&self) -> Option<&str> {
        self.undo.last().map(|t| t.label.as_str())
    }

    /// Returns the label of the next transaction that would be redone.
    pub fn redo_label(&self) -> Option<&str> {
        self.redo.last().map(|t| t.label.as_str())
    }
}

fn read_assertions<'de, D>(
    deserializer: D,
) -> std::result::Result<Vec<(AssertionKey, Assertion)>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let mut assertions = Vec::<(AssertionKey, Assertion)>::deserialize(deserializer)?;
    assertions.sort_by(|(a, _), (b, _)| a.cmp(b));
    Ok(assertions)
}

#[cfg(test)]
mod tests;
