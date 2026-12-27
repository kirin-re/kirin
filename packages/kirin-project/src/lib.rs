//! Storage of user knowledge about a program in `.kirin` project files.
//!
//! A `.kirin` project is an SQLite database that [`Store`] reads and writes. It has the
//! application ID `KIRN` and schema version [`PROJECT_VERSION`].
//!
//! A project contains the programs and source files of a project and user edits (e.g. renames,
//! comments, and types). The edits are stored as transactions that can be undone and redone.
//!
//! These edits are separate from replaceable analysis snapshots and from UI layouts.
//! [`Project`] is an in-memory copy of a project, read from a store at one revision.

mod store;

pub use store::{Error, Result, Store};

use kirin_core::Location;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Schema version that [`Store`] writes and accepts, stored in the `user_version` pragma.
pub const PROJECT_VERSION: u32 = 4;

/// Source of an [`Assertion`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Origin {
    /// Recorded by the user.
    User,
    /// Recorded by an extension.
    Extension(String),
    /// Imported from another source.
    ///
    /// The string is the label of that source, such as a header file, `pasted C`, or `debug info`.
    Imported(String),
}

/// A value recorded for an [`AssertionKey`], such as a name or a comment.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Assertion {
    /// Recorded value. Its format depends on the property.
    pub value: String,
    /// Where the value came from.
    pub origin: Origin,
}

/// Key of an [`Assertion`], combining its location and property name.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct AssertionKey {
    /// Location that the assertion describes.
    pub location: Location,
    /// Property name, namespaced by kind, such as `annotation.name`.
    pub property: String,
}

/// Change to one assertion within a [`Transaction`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Change {
    /// Assertion that the change applies to.
    pub key: AssertionKey,
    /// Value before the change, or `None` if the assertion did not exist.
    pub before: Option<Assertion>,
    /// Value after the change, or `None` if the change removes the assertion.
    pub after: Option<Assertion>,
}

/// Group of assertion changes that is undone and redone as one step.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Transaction {
    /// Step name shown in the undo and redo menus.
    pub label: String,
    /// Changes to apply in order. Each key may appear only once.
    pub changes: Vec<Change>,
}

/// Program entry stored in a project.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProgramRecord {
    /// Content identity of the program, matched by the `program` field of its [`Location`]s.
    pub id: String,
    /// Display name of the program within the project.
    pub name: String,
    /// Processor the program was loaded for.
    pub processor: String,
    /// Kuna tag of the engine that loaded the program.
    pub engine_version: String,
    /// Source file that this program's loader interpretation reads from.
    pub primary_source: String,
    /// Engine selector when this program is a member of a static-library source.
    #[serde(default)]
    pub member: Option<String>,
    /// JSON-encoded raw import settings for headerless binaries.
    #[serde(default)]
    pub raw_import: Option<String>,
    /// JSON-encoded analysis options when analyzed.
    #[serde(default)]
    pub analysis_options: Option<String>,
    /// If true, the user marked this program as labeled by hand and left it unanalyzed on purpose.
    #[serde(default)]
    pub analysis_manual: bool,
}

/// Source file embedded in a project.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceFile {
    /// Content identity in the form `sha256:` followed by the hex hash of the contents.
    pub id: String,
    /// File name. Kirin uses it when it unpacks the file.
    pub name: String,
    /// Size of the contents in bytes. It must match the embedded bytes.
    pub size: u64,
}

/// JSON payload that an extension stores under its namespace.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ExtensionData {
    /// Version of the payload's format. The extension sets it.
    pub schema: u32,
    /// Payload in a format that the extension defines.
    pub value: serde_json::Value,
}

/// Copy of a project's contents at one revision, read from a [`Store`].
///
/// Edits made to the store afterwards do not change the copy.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Project {
    /// Schema version that the snapshot was read with. It is [`PROJECT_VERSION`].
    pub schema: u32,
    /// Revision the snapshot was read at. Edits pass it back as their expected revision.
    pub revision: u64,
    /// Programs in the project in the order they were added.
    pub programs: Vec<ProgramRecord>,
    /// Metadata of the embedded source files. They are sorted by identity.
    #[serde(default)]
    pub sources: Vec<SourceFile>,
    // The entries are sorted by key, which `assertion` relies on for its binary search.
    // `Store::snapshot` returns them in that order, and deserialization sorts them too.
    #[serde(deserialize_with = "read_assertions")]
    assertions: Vec<(AssertionKey, Assertion)>,
    undo: Vec<Transaction>,
    redo: Vec<Transaction>,
    /// Extension payloads keyed by their namespace.
    pub extensions: BTreeMap<String, ExtensionData>,
}

impl Default for Project {
    fn default() -> Self {
        Self {
            schema: PROJECT_VERSION,
            revision: 0,
            programs: vec![],
            sources: vec![],
            assertions: vec![],
            undo: vec![],
            redo: vec![],
            extensions: BTreeMap::new(),
        }
    }
}

impl Project {
    /// Returns all assertions in key order.
    pub fn assertions(&self) -> impl Iterator<Item = (&AssertionKey, &Assertion)> {
        self.assertions.iter().map(|(key, value)| (key, value))
    }

    /// Returns the assertion stored under `key`, or `None` if there is none.
    pub fn assertion(&self, key: &AssertionKey) -> Option<&Assertion> {
        self.assertions
            .binary_search_by(|(candidate, _)| candidate.cmp(key))
            .ok()
            .map(|index| &self.assertions[index].1)
    }

    /// Returns the label of the transaction that undo would revert, or `None` if there is none.
    pub fn undo_label(&self) -> Option<&str> {
        self.undo.last().map(|t| t.label.as_str())
    }

    /// Returns the label of the transaction that redo would reapply, or `None` if there is none.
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
