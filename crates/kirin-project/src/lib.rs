//! Durable user knowledge, revision-checked transactions, and project persistence.
//!
//! Analysis snapshots and workspace layouts do not belong in this crate.
//! Only application services commit edits; renderers and runtimes submit requests.
//! `Store` persists a normalized SQLite database, identified by application_id KIRN
//! and user_version 1. `Project` is an explicitly materialized read snapshot, not a
//! serialized project file. There is no JSON project reader or migration path.
use kirin_domain::Location;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
mod store;
pub use store::{Error, Result, Store};

pub const PROJECT_VERSION: u32 = 1;
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Origin {
    User,
    Extension(String),
    Imported(String),
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Assertion {
    pub value: String,
    pub origin: Origin,
}
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct AssertionKey {
    pub location: Location,
    pub property: String,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Change {
    pub key: AssertionKey,
    pub before: Option<Assertion>,
    pub after: Option<Assertion>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Transaction {
    pub label: String,
    pub changes: Vec<Change>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ImageIdentity {
    pub id: String,
    pub original_path: String,
    pub sha256: String,
    pub processor: String,
    pub processor_version: String,
    pub abi: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ExtensionData {
    pub schema: u32,
    pub value: serde_json::Value,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Project {
    pub schema: u32,
    pub revision: u64,
    pub images: Vec<ImageIdentity>,
    // Materialized snapshot order is independent of the SQLite storage layout.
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
            assertions: vec![],
            undo: vec![],
            redo: vec![],
            extensions: BTreeMap::new(),
        }
    }
}
impl Project {
    pub fn assertions(&self) -> impl Iterator<Item = (&AssertionKey, &Assertion)> {
        self.assertions.iter().map(|(key, value)| (key, value))
    }
    pub fn assertion(&self, key: &AssertionKey) -> Option<&Assertion> {
        self.assertions
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v)
    }
    pub fn undo_label(&self) -> Option<&str> {
        self.undo.last().map(|t| t.label.as_str())
    }
    pub fn redo_label(&self) -> Option<&str> {
        self.redo.last().map(|t| t.label.as_str())
    }
}

#[cfg(test)]
mod tests;
