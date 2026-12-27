//! Reading user knowledge from the project store and committing edits to it.
//!
//! [`Knowledge`] is an immutable snapshot of a project file. Each edit commits a transaction to the
//! store and returns a new snapshot. Each submodule adds the edits and queries for one kind of
//! knowledge (e.g. types, locals, or classifications).

pub mod action;
pub mod call_signatures;
pub mod constant_display;
pub mod local_comments;
pub mod locals;
pub mod signatures;
pub mod splits;
pub mod types;
pub mod union_fields;

mod classification;
mod functions;
mod language;
mod memory;
mod seeds;

pub use classification::{Classification, ClassifiedRange};
pub use functions::{FunctionEdit, Prototype, apply as apply_function_edits};

use crate::memory::layout::Layout;
use crate::project::store_error_text;
use action::Action;
use kirin_core::{
    Location,
    program::Program,
    types::{DebugInfo, TypeDef, TypeId, TypeTable},
};
use kirin_project::{
    Assertion, AssertionKey, Change, ExtensionData, Origin, ProgramRecord, Project, Store,
    Transaction,
};
use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
};

//
// MARK: Annotations
//

/// Kind of free-text annotation stored at an address.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Property {
    /// Name of the address. Symbol lookup and `goto` use it.
    Name,
    /// Comment on the address.
    Comment,
    /// Comment on the function that starts at the address.
    FunctionComment,
}

impl Property {
    fn key(self) -> &'static str {
        match self {
            Self::Name => "annotation.name",
            Self::Comment => "annotation.comment",
            Self::FunctionComment => "annotation.function-comment",
        }
    }

    /// Returns the kind of annotation that search results and the Inventory show for the property.
    pub fn kind_name(self) -> String {
        match self {
            Self::Name => tr!("annotation-kind-name"),
            Self::Comment => tr!("annotation-kind-comment"),
            Self::FunctionComment => tr!("annotation-kind-function-comment"),
        }
    }
}

/// Returns a single-line preview of an annotation that is cut to 120 characters.
///
/// Each whitespace character is replaced by a space, and an ellipsis marks a cut. Result rows use
/// the short form to stay compact. The Context panel and the editor show the complete annotation.
pub fn annotation_preview(value: &str) -> String {
    let mut chars = value
        .chars()
        .map(|ch| if ch.is_whitespace() { ' ' } else { ch });
    let mut preview: String = chars.by_ref().take(120).collect();
    if chars.next().is_some() {
        preview.push('…');
    }
    preview
}

/// Maximum number of staged assertion changes allowed in one extension batch (RFC 0013).
pub const MAX_BATCH_CHANGES: usize = 50_000;

/// Project assertion changes that are collected and then committed as one undo step (RFC 0007, 0013).
///
/// Extensions edit through a batch, so that everything one command changes is undone together.
pub struct Batch {
    origin: Origin,
    changes: BTreeMap<AssertionKey, Change>,
    /// Classification ranges staged in this batch, checked for concurrent overlaps at commit time.
    touched_classification_ranges: Vec<(String, String, std::ops::Range<u64>)>,
    /// Function edits staged in this batch (`(image, address_space, start, end)`), checked for
    /// concurrent overlaps at commit time.
    touched_function_ranges: Vec<(String, String, u64, Option<u64>)>,
    /// User type IDs referenced by staged data classifications or function signatures
    /// (`(image, type_id, existed_as_user_type_at_staging)`).
    referenced_types: std::collections::BTreeSet<(String, TypeId, bool)>,
}

impl Batch {
    /// Creates an empty batch whose changes are recorded as coming from `origin`.
    pub fn new(origin: Origin) -> Self {
        Self {
            origin,
            changes: BTreeMap::new(),
            touched_classification_ranges: Vec::new(),
            touched_function_ranges: Vec::new(),
            referenced_types: std::collections::BTreeSet::new(),
        }
    }

    /// Returns the number of staged assertion changes in this batch.
    pub fn len(&self) -> usize {
        self.changes.len()
    }

    /// Merges `changes` (computed against `base` + current batch) into `self`, preserving the
    /// original `before` value from `base` and applying `self.origin` to every non-empty `after`.
    pub(super) fn apply_changes(
        &mut self,
        base: &Knowledge,
        changes: Vec<Change>,
    ) -> Result<(), String> {
        let mut next = self.changes.clone();
        for change in changes {
            let key = change.key;
            let base_before = base.project.assertion(&key).cloned();
            let after = change.after.map(|mut a| {
                a.origin = self.origin.clone();
                a
            });
            if base_before == after {
                next.remove(&key);
            } else {
                next.insert(
                    key.clone(),
                    Change {
                        key,
                        before: base_before,
                        after,
                    },
                );
            }
        }
        if next.len() > MAX_BATCH_CHANGES {
            return Err(format!(
                "staged edits exceed the {MAX_BATCH_CHANGES} assertion limit for one run"
            ));
        }
        self.changes = next;
        Ok(())
    }

    pub(super) fn record_classification_range(
        &mut self,
        program: &Program,
        range: std::ops::Range<u64>,
    ) {
        self.touched_classification_ranges.push((
            program.id.clone(),
            program.address_space.clone(),
            range,
        ));
    }

    pub(super) fn record_function_range(
        &mut self,
        program: &Program,
        start: u64,
        end: Option<u64>,
    ) {
        self.touched_function_ranges.push((
            program.id.clone(),
            program.address_space.clone(),
            start,
            end,
        ));
    }

    pub(super) fn record_referenced_type(
        &mut self,
        base: &Knowledge,
        program: &Program,
        id: TypeId,
    ) {
        let existed_as_user = base
            .user_types(program)
            .get(&id)
            .is_some_and(Option::is_some);
        self.referenced_types
            .insert((program.id.clone(), id, existed_as_user));
    }

    /// Returns the value that the batch gives the annotation of kind `property` at `location`.
    ///
    /// # Returns
    ///
    /// - `None` if the batch does not change the annotation.
    /// - `Some(None)` if the batch removes it.
    /// - `Some(Some(value))` if the batch sets it to `value`.
    pub fn value(&self, location: &Location, property: Property) -> Option<Option<&str>> {
        let key = AssertionKey {
            location: location.clone(),
            property: property.key().into(),
        };
        self.changes
            .get(&key)
            .map(|change| change.after.as_ref().map(|after| after.value.as_str()))
    }

    /// Returns the staged value of an arbitrary assertion `property` at `location`.
    pub fn raw_value(&self, location: &Location, property: &str) -> Option<Option<&str>> {
        let key = AssertionKey {
            location: location.clone(),
            property: property.into(),
        };
        self.changes
            .get(&key)
            .map(|change| change.after.as_ref().map(|after| after.value.as_str()))
    }

    /// Returns `(virtual_address, present)` pairs for staged changes matching `property` in
    /// `image` and `space`.
    pub fn staged_addresses_for_property(
        &self,
        image: &str,
        address_space: &str,
        property: &str,
    ) -> Vec<(u64, bool)> {
        self.changes
            .iter()
            .filter(|(key, _)| {
                key.property == property
                    && key.location.program == image
                    && key.location.address_space == address_space
            })
            .map(|(key, change)| (key.location.virtual_address, change.after.is_some()))
            .collect()
    }

    /// Returns `true` if the batch changes nothing.
    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }
}

//
// MARK: Snapshots
//

/// Snapshot of the user knowledge in a project file.
///
/// Edits are committed to the database at the path of the snapshot.
#[derive(Clone)]
pub struct Knowledge {
    project: Project,
    path: PathBuf,

    /// Facts parsed from `project`. Every clone of this snapshot shares them.
    index: Arc<Index>,
}

// Image and address space of a program. Most knowledge is scoped by it.
type Scope = (String, String);

// Facts of one kind for each program of a project, or the error from reading them.
type Facts<T> = HashMap<Scope, Result<T, String>>;

/// Typed knowledge parsed from a single snapshot.
///
/// Each kind is parsed for every program of the project in one scan on its first query. A snapshot
/// never changes, so the parsed facts stay valid as long as it lives.
#[derive(Default)]
struct Index {
    classifications: OnceLock<Facts<Vec<ClassifiedRange>>>,
    functions: OnceLock<Facts<BTreeMap<u64, FunctionEdit>>>,
    seeds: OnceLock<Facts<BTreeMap<u64, Option<String>>>>,
    layouts: OnceLock<Facts<Layout>>,

    /// Named addresses before they are filtered to the regions of a program.
    names: OnceLock<HashMap<Scope, Vec<u64>>>,

    /// User type overrides keyed by image. A `None` value deletes a debug-info type.
    types: OnceLock<HashMap<String, BTreeMap<TypeId, Option<TypeDef>>>>,

    /// Type table that was last composed, with the debug layer under it.
    ///
    /// The layer is matched by pointer. Because the cache contains an `Arc` of the layer, no other
    /// layer can be allocated at that address while the entry exists.
    composed: Mutex<Option<(Arc<DebugInfo>, Arc<TypeTable>)>>,
}

fn scope(program: &Program) -> Scope {
    (program.id.clone(), program.address_space.clone())
}

// Returns the facts of `program`, or `None` if the project has no facts for it.
fn scoped<'a, T>(facts: &'a Facts<T>, program: &Program) -> Result<Option<&'a T>, String> {
    match facts.get(&scope(program)) {
        None => Ok(None),
        Some(Ok(facts)) => Ok(Some(facts)),
        Some(Err(error)) => Err(error.clone()),
    }
}

impl Knowledge {
    /// Returns the path of the project database.
    pub fn project_path(&self) -> &Path {
        &self.path
    }

    /// Opens an existing project database, which is the working copy of a project.
    ///
    /// # Errors
    ///
    /// Returns a message if the database cannot be opened or does not describe a program.
    pub fn open_working(path: &Path) -> Result<Self, String> {
        let project = Store::open(path)
            .and_then(|store| store.snapshot())
            .map_err(|e| tr!("project-unreadable", error = store_error_text(&e)))?;
        if project.programs.is_empty() {
            return Err(tr!("project-has-no-program"));
        }
        Ok(Self {
            project,
            path: path.to_owned(),
            index: Arc::default(),
        })
    }

    /// Returns the source files embedded in the project.
    pub fn sources(&self) -> &[kirin_project::SourceFile] {
        &self.project.sources
    }

    /// Returns the project's programs in the order they were added.
    pub fn programs(&self) -> &[kirin_project::ProgramRecord] {
        &self.project.programs
    }

    /// Opens the database at `path` for `program`. If it does not exist, it is created without
    /// sources.
    ///
    /// Tests and tools use this function. The application opens projects through [`crate::project`]
    /// instead.
    ///
    /// # Errors
    ///
    /// Returns a message if the database cannot be opened or created, or if it does not describe
    /// the image of `program`.
    pub fn load_at(
        program: &Program,
        _source: Option<&Path>,
        path: PathBuf,
    ) -> Result<Self, String> {
        let empty_source = kirin_project::SourceFile {
            id: program.id.clone(),
            name: program.name.clone(),
            size: 0,
        };
        let record = ProgramRecord {
            id: program.id.clone(),
            name: program.name.clone(),
            processor: program.architecture.clone(),
            engine_version: kirin_analysis::ENGINE.into(),
            primary_source: empty_source.id.clone(),
            member: program.member.as_ref().map(|m| m.selector.clone()),
            raw_import: None,
            analysis_options: None,
            analysis_manual: false,
        };
        let store = if path.try_exists().map_err(|e| e.to_string())? {
            Store::open(&path)
        } else {
            match Store::create(&path, &[(empty_source, &[])], &[record]) {
                Err(kirin_project::Error::Io(error))
                    if error.kind() == std::io::ErrorKind::AlreadyExists =>
                {
                    Store::open(&path)
                }
                result => result,
            }
        }
        .map_err(|e| tr!("project-unreadable", error = store_error_text(&e)))?;
        let project = store.snapshot().map_err(|e| store_error_text(&e))?;
        if !project.programs.iter().any(|p| p.id == program.id) {
            return Err(tr!("project-for-other-program"));
        }
        Ok(Self {
            project,
            path,
            index: Arc::default(),
        })
    }

    /// Returns the annotations of `program` that lie in its mapped regions.
    pub fn annotations<'a>(
        &'a self,
        program: &'a Program,
    ) -> impl Iterator<Item = (&'a Location, Property, &'a str)> {
        self.project
            .assertions()
            .filter_map(move |(key, assertion)| {
                let location = &key.location;
                if location.program != program.id
                    || location.address_space != program.address_space
                    || !program
                        .regions
                        .iter()
                        .any(|region| region.contains(location.virtual_address))
                {
                    return None;
                }
                let property = match key.property.as_str() {
                    "annotation.name" => Property::Name,
                    "annotation.comment" => Property::Comment,
                    "annotation.function-comment" => Property::FunctionComment,
                    _ => return None,
                };
                Some((location, property, assertion.value.as_str()))
            })
    }

    /// Returns the addresses of `program` that the user named.
    pub fn named_addresses(&self, program: &Program) -> std::collections::BTreeSet<u64> {
        let names = self.index.names.get_or_init(|| {
            self.grouped(|property| property == Property::Name.key())
                .into_iter()
                .map(|(scope, entries)| {
                    let named = entries
                        .into_iter()
                        .filter(|(_, assertion)| !assertion.value.is_empty())
                        .map(|(key, _)| key.location.virtual_address)
                        .collect();
                    (scope, named)
                })
                .collect()
        });
        names
            .get(&scope(program))
            .into_iter()
            .flatten()
            .copied()
            .filter(|&address| program.regions.iter().any(|r| r.contains(address)))
            .collect()
    }

    // Returns the assertions whose property passes `wanted`, grouped by program.
    fn grouped(
        &self,
        wanted: impl Fn(&str) -> bool,
    ) -> HashMap<Scope, Vec<(&AssertionKey, &Assertion)>> {
        let mut groups: HashMap<Scope, Vec<_>> = HashMap::new();
        for (key, assertion) in self.project.assertions() {
            if wanted(&key.property) {
                let location = &key.location;
                groups
                    .entry((location.program.clone(), location.address_space.clone()))
                    .or_default()
                    .push((key, assertion));
            }
        }
        groups
    }

    /// Returns the project revision. It increases with every committed edit.
    pub fn revision(&self) -> u64 {
        self.project.revision
    }

    /// Returns the annotation of kind `property` at `location`.
    pub fn value(&self, location: &Location, property: Property) -> Option<&str> {
        self.project
            .assertion(&AssertionKey {
                location: location.clone(),
                property: property.key().into(),
            })
            .map(|a| a.value.as_str())
    }

    /// Returns the name of the edit that redo would restore.
    pub fn redo_label(&self) -> Option<String> {
        self.project.redo_label().map(Action::text_of)
    }

    /// Returns the name of the edit that undo would revert.
    pub fn undo_label(&self) -> Option<String> {
        self.project.undo_label().map(Action::text_of)
    }

    //
    // MARK: Editing
    //

    /// Sets the annotation of kind `property` at `location`, or clears it if `value` is blank.
    ///
    /// Names are trimmed. Returns an unchanged snapshot if the annotation is already `value`.
    ///
    /// # Errors
    ///
    /// Returns a message for the user in these cases:
    ///
    /// - `expected_revision` is not the current revision.
    /// - `location` is not mapped in `program`.
    /// - A name is longer than 128 characters or contains control characters.
    /// - The value is larger than 64 KiB.
    /// - The commit fails.
    pub fn edit(
        &self,
        expected_revision: u64,
        program: &Program,
        location: Location,
        property: Property,
        value: String,
    ) -> Result<Self, String> {
        if expected_revision != self.revision() {
            return Err(tr!("project-changed-reopen-form"));
        }
        match self.annotation_change(program, location, property, value, Origin::User)? {
            None => Ok(self.clone()),
            Some(change) => self.commit_changes(
                expected_revision,
                Action::Annotate { property },
                vec![change],
            ),
        }
    }

    // Returns the change that sets a single annotation, or `None` if the annotation is already
    // `value`.
    fn annotation_change(
        &self,
        program: &Program,
        location: Location,
        property: Property,
        value: String,
        origin: Origin,
    ) -> Result<Option<Change>, String> {
        if location.program != program.id
            || location.address_space != program.address_space
            || !program
                .regions
                .iter()
                .any(|r| r.contains(location.virtual_address))
        {
            return Err(tr!("address-not-mapped-here"));
        }
        let value = if property == Property::Name {
            value.trim().to_owned()
        } else {
            value
        };
        if property == Property::Name
            && (value.chars().count() > 128 || value.chars().any(char::is_control))
        {
            return Err(tr!("name-too-long"));
        }
        if value.len() > 65536 {
            return Err(tr!("text-too-long"));
        }
        let key = AssertionKey {
            location,
            property: property.key().into(),
        };
        let before = self.project.assertion(&key).cloned();
        let after = if value.trim().is_empty() {
            None
        } else {
            Some(Assertion { value, origin })
        };
        Ok((before != after).then_some(Change { key, before, after }))
    }

    /// Adds the change that sets the annotation of kind `property` at `location` to `batch`.
    ///
    /// A later change to the same annotation replaces the earlier one. The value is checked as
    /// [`Knowledge::edit`] checks it, and the change is recorded with the origin of the batch.
    ///
    /// # Errors
    ///
    /// Returns a message for the user if `location` is not mapped in `program` or the value is
    /// too long.
    pub fn batch_annotation(
        &self,
        batch: &mut Batch,
        program: &Program,
        location: Location,
        property: Property,
        value: String,
    ) -> Result<(), String> {
        let key = AssertionKey {
            location: location.clone(),
            property: property.key().into(),
        };
        let change =
            self.annotation_change(program, location, property, value, batch.origin.clone())?;
        let changes = match change {
            Some(change) => vec![change],
            None => vec![Change {
                key: key.clone(),
                before: self.project.assertion(&key).cloned(),
                after: self.project.assertion(&key).cloned(),
            }],
        };
        batch.apply_changes(self, changes)
    }

    /// Returns the value of an arbitrary assertion `property` at `location`.
    pub fn raw_value(&self, location: &Location, property: &str) -> Option<&str> {
        self.project
            .assertion(&AssertionKey {
                location: location.clone(),
                property: property.into(),
            })
            .map(|a| a.value.as_str())
    }

    /// Returns all virtual addresses in `program` that have an assertion for `property`, in
    /// ascending order.
    pub fn addresses_with_property(&self, program: &Program, property: &str) -> Vec<u64> {
        let mut addresses: Vec<u64> = self
            .project
            .assertions()
            .filter(|(key, _)| {
                key.property == property
                    && key.location.program == program.id
                    && key.location.address_space == program.address_space
            })
            .map(|(key, _)| key.location.virtual_address)
            .collect();
        addresses.sort_unstable();
        addresses.dedup();
        addresses
    }

    /// Returns the JSON payload stored in the project's `extension_data` table under `namespace`.
    pub fn extension_payload(&self, namespace: &str) -> Option<&serde_json::Value> {
        self.project
            .extensions
            .get(namespace)
            .map(|data| &data.value)
    }

    /// Writes `value` into the project's `extension_data` table under `namespace` and returns the
    /// refreshed snapshot. Extension payloads are not undo steps.
    ///
    /// # Errors
    ///
    /// Returns a message for the user if the revision is stale or the store write fails.
    pub fn set_extension_payload(
        &self,
        expected_revision: u64,
        namespace: &str,
        value: serde_json::Value,
    ) -> Result<Self, String> {
        if expected_revision != self.revision() {
            return Err(tr!("project-changed-retry"));
        }
        let mut store = Store::open(&self.path).map_err(|e| store_error_text(&e))?;
        store
            .set_extension(
                expected_revision,
                namespace,
                &ExtensionData { schema: 1, value },
            )
            .map_err(|e| store_error_text(&e))?;
        Ok(Self {
            project: store.snapshot().map_err(|e| store_error_text(&e))?,
            path: self.path.clone(),
            index: Arc::default(),
        })
    }

    /// Stages an extension address-data assertion under `property` at `location` into `batch`.
    ///
    /// `Some(value)` sets the value (including empty strings); `None` deletes the assertion.
    ///
    /// # Errors
    ///
    /// Returns a message for the user if `location` is unmapped in `program`.
    pub fn batch_extension_data(
        &self,
        batch: &mut Batch,
        program: &Program,
        location: Location,
        property: String,
        value: Option<String>,
    ) -> Result<(), String> {
        if location.program != program.id
            || location.address_space != program.address_space
            || !program
                .regions
                .iter()
                .any(|r| r.contains(location.virtual_address))
        {
            return Err(tr!("address-not-mapped-here"));
        }
        let key = AssertionKey { location, property };
        let before = self.project.assertion(&key).cloned();
        let after = value.map(|value| Assertion {
            value,
            origin: batch.origin.clone(),
        });
        batch.apply_changes(self, vec![Change { key, before, after }])
    }

    /// Commits the changes of `batch` as one undoable step named by `action`.
    ///
    /// Returns an unchanged snapshot if the batch is empty.
    ///
    /// # Errors
    ///
    /// Returns a message for the user if `expected_revision` is not the current revision or the
    /// commit fails.
    pub fn commit_batch(
        &self,
        expected_revision: u64,
        action: Action,
        batch: Batch,
    ) -> Result<Self, String> {
        self.commit_changes(
            expected_revision,
            action,
            batch.changes.into_values().collect(),
        )
    }

    /// Commits `batch` (staged against `base_revision`) onto `self`, allowing concurrent edits to
    /// disjoint assertions per RFC 0007.
    ///
    /// If `self` is at a newer revision than `base_revision`, every staged change's `before`
    /// value must still match the current assertion in `self`; otherwise a conflict error is
    /// returned and nothing is committed.
    ///
    /// # Errors
    ///
    /// Returns a message for the user if a staged assertion changed concurrently or the commit
    /// fails.
    pub fn commit_batch_merging(
        &self,
        base_revision: u64,
        action: Action,
        batch: Batch,
    ) -> Result<Self, String> {
        if batch.is_empty() {
            return Ok(self.clone());
        }
        let current_revision = self.revision();
        if current_revision != base_revision {
            const CONFLICT: &str =
                "The project changed in a conflicting area while the extension was running.";
            for change in batch.changes.values() {
                if self.project.assertion(&change.key) != change.before.as_ref() {
                    return Err(CONFLICT.into());
                }
            }
            // Structural check 1: no concurrent classification range overlaps any staged range.
            if !batch.touched_classification_ranges.is_empty() {
                let mut by_scope: HashMap<(&str, &str), Vec<std::ops::Range<u64>>> = HashMap::new();
                for (img, space, range) in &batch.touched_classification_ranges {
                    by_scope
                        .entry((img.as_str(), space.as_str()))
                        .or_default()
                        .push(range.clone());
                }
                for ((img, space), staged_ranges) in by_scope {
                    let entries: Vec<(&AssertionKey, &Assertion)> = self
                        .project
                        .assertions()
                        .filter(|(k, _)| {
                            (k.property == "analysis.classification"
                                || k.property == "analysis.range-end")
                                && k.location.program == img
                                && k.location.address_space == space
                        })
                        .collect();
                    if let Ok(current_ranges) = classification::parse_ranges_pub(entries) {
                        for cur in current_ranges {
                            let overlaps = staged_ranges
                                .iter()
                                .any(|r| cur.range.start < r.end && r.start < cur.range.end);
                            if !overlaps {
                                continue;
                            }
                            let loc = Location {
                                program: img.into(),
                                address_space: space.into(),
                                virtual_address: cur.range.start,
                            };
                            let kind_key = AssertionKey {
                                location: loc.clone(),
                                property: "analysis.classification".into(),
                            };
                            let end_key = AssertionKey {
                                location: loc,
                                property: "analysis.range-end".into(),
                            };
                            if !batch.changes.contains_key(&kind_key)
                                && !batch.changes.contains_key(&end_key)
                            {
                                return Err(CONFLICT.into());
                            }
                        }
                    }
                }
            }
            // Structural check 2: no concurrent function edit overlaps a staged function range.
            for (img, space, start, end) in &batch.touched_function_ranges {
                let staged_end = end.unwrap_or(start.saturating_add(1));
                for (key, assertion) in self.project.assertions() {
                    if key.property != "analysis.function"
                        || key.location.program != *img
                        || key.location.address_space != *space
                        || batch.changes.contains_key(key)
                    {
                        continue;
                    }
                    let cur_start = key.location.virtual_address;
                    let cur_end = serde_json::from_str::<FunctionEdit>(&assertion.value)
                        .ok()
                        .and_then(|e| e.end)
                        .unwrap_or(cur_start.saturating_add(1));
                    if cur_start < staged_end && *start < cur_end {
                        return Err(CONFLICT.into());
                    }
                }
            }
            // Structural check 3: any user type referenced by staged data/signatures must still
            // exist after applying the batch's own type edits.
            for (img, id, existed_as_user) in &batch.referenced_types {
                let key = AssertionKey {
                    location: Location {
                        program: img.clone(),
                        address_space: types::SPACE.into(),
                        virtual_address: id.0.into(),
                    },
                    property: "type.definition".into(),
                };
                if let Some(change) = batch.changes.get(&key) {
                    if change.after.as_ref().is_none_or(|a| a.value == "null") {
                        return Err(CONFLICT.into());
                    }
                } else {
                    match self.project.assertion(&key) {
                        Some(a) if a.value == "null" => return Err(CONFLICT.into()),
                        None if *existed_as_user => return Err(CONFLICT.into()),
                        _ => {}
                    }
                }
            }
        }
        self.commit_changes(
            current_revision,
            action,
            batch.changes.into_values().collect(),
        )
    }

    // Commits `changes` as a single undoable transaction and returns the new snapshot.
    fn commit_changes(
        &self,
        expected_revision: u64,
        action: Action,
        changes: Vec<Change>,
    ) -> Result<Self, String> {
        if expected_revision != self.revision() {
            return Err(tr!("project-changed-retry"));
        }
        if changes.is_empty() {
            return Ok(self.clone());
        }
        let mut store = Store::open(&self.path).map_err(|e| store_error_text(&e))?;
        store
            .commit(
                expected_revision,
                Transaction {
                    label: action.stored(),
                    changes,
                },
            )
            .map_err(|e| store_error_text(&e))?;
        Ok(Self {
            project: store.snapshot().map_err(|e| store_error_text(&e))?,
            path: self.path.clone(),
            index: Arc::default(),
        })
    }

    /// Reverts the last edit and returns the new snapshot.
    ///
    /// # Errors
    ///
    /// Returns a message if the revision is stale, there is nothing to undo, or the store fails.
    pub fn undo(&self, expected_revision: u64) -> Result<Self, String> {
        let mut store = Store::open(&self.path).map_err(|e| store_error_text(&e))?;
        store
            .undo(expected_revision)
            .map_err(|e| store_error_text(&e))?;
        Ok(Self {
            project: store.snapshot().map_err(|e| store_error_text(&e))?,
            path: self.path.clone(),
            index: Arc::default(),
        })
    }

    /// Restores the last undone edit and returns the new snapshot.
    ///
    /// # Errors
    ///
    /// Returns a message if the revision is stale, there is nothing to redo, or the store fails.
    pub fn redo(&self, expected_revision: u64) -> Result<Self, String> {
        let mut store = Store::open(&self.path).map_err(|e| store_error_text(&e))?;
        store
            .redo(expected_revision)
            .map_err(|e| store_error_text(&e))?;
        Ok(Self {
            project: store.snapshot().map_err(|e| store_error_text(&e))?,
            path: self.path.clone(),
            index: Arc::default(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn annotations_survive_reload_reject_stale_edits_and_undo_durably() {
        let program = kirin_core::program::sample();
        let path = std::env::temp_dir().join(format!(
            "kirin-knowledge-{}.kirin",
            crate::scratch::unique()
        ));
        let empty = Knowledge::load_at(&program, None, path.clone()).unwrap();
        let location = program.location(0x1000);
        let renamed = empty
            .edit(
                0,
                &program,
                location.clone(),
                Property::Name,
                "entry_checked".into(),
            )
            .unwrap();
        assert_eq!(renamed.revision(), 1);
        assert!(
            empty
                .edit(
                    0,
                    &program,
                    location.clone(),
                    Property::Name,
                    "stale".into()
                )
                .is_err()
        );

        let loaded = Knowledge::load_at(&program, None, path.clone()).unwrap();
        assert_eq!(
            loaded.value(&location, Property::Name),
            Some("entry_checked")
        );

        let commented = loaded
            .edit(
                1,
                &program,
                location.clone(),
                Property::Comment,
                "Validated entry".into(),
            )
            .unwrap();
        let found =
            crate::search::search_with_knowledge(&program, Some(&commented), "VALIDATED", 20);
        assert_eq!(found.matches.len(), 1);
        assert_eq!(found.matches[0].destination, location);
        assert!(found.matches[0].description.contains("Comment annotation"));
        let inventory =
            crate::inventory::rows_with_knowledge(&program, Some(&commented), "ENTRY_CHECKED");
        assert_eq!(inventory.len(), 4);
        assert!(inventory[0].label.starts_with("Code"));
        assert_eq!(inventory[1].label, "entry_checked");
        assert_eq!(inventory[1].address, Some(0x1000));
        assert!(inventory[2].label.starts_with("Annotations"));
        assert_eq!(
            crate::symbols::name(&program, Some(&commented), 0x1000),
            Some("entry_checked")
        );
        assert_eq!(crate::symbols::name(&program, None, 0x1000), Some("main"));
        assert_eq!(
            crate::symbols::name(&program, Some(&commented), 0x1001),
            None
        );
        assert_eq!(
            crate::symbols::name(&program, Some(&commented), 0x2000),
            Some("greeting")
        );
        assert_eq!(program.function_at(0x1000).unwrap().name, "main");
        assert_eq!(
            crate::goto::resolve(&program, Some(&commented), 0x1040, "entry_checked+12"),
            Ok(0x1012)
        );
        assert_eq!(
            crate::goto::resolve(&program, Some(&commented), 0x1040, "main"),
            Ok(0x1000)
        );
        assert_eq!(
            crate::symbols::operands(&program, Some(&commented), 0, "0x1000", Some(0x1000)),
            "entry_checked"
        );
        assert_eq!(
            crate::symbols::operands(&program, Some(&commented), 0, "main", Some(0x1000)),
            "entry_checked"
        );
        assert_eq!(
            crate::symbols::operands(&program, Some(&commented), 0, "0x1012", Some(0x1012)),
            "loc_1012"
        );

        let original = crate::inventory::rows_with_knowledge(&program, Some(&commented), "main");
        assert_eq!(original[1].label, "entry_checked");
        let limited = crate::search::search_with_knowledge(&program, Some(&commented), "entry", 1);
        assert_eq!(limited.matches.len(), 1);
        assert!(limited.truncated);
        let mut other = program.clone();
        other.id = "other-image".into();
        assert_eq!(commented.annotations(&other).count(), 0);
        other = program.clone();
        other.regions.clear();
        assert_eq!(commented.annotations(&other).count(), 0);
        let undone = commented.undo(2).unwrap();
        assert_eq!(
            undone.value(&location, Property::Name),
            Some("entry_checked")
        );
        assert_eq!(undone.value(&location, Property::Comment), None);
        assert!(
            crate::search::search_with_knowledge(&program, Some(&undone), "Validated", 20)
                .matches
                .is_empty()
        );
        assert_eq!(
            Knowledge::load_at(&program, None, path.clone())
                .unwrap()
                .revision(),
            3
        );
        assert!(
            undone
                .edit(
                    3,
                    &program,
                    program.location(0x9999),
                    Property::Comment,
                    "unmapped".into()
                )
                .is_err()
        );

        let reloaded = Knowledge::load_at(&program, None, path.clone()).unwrap();
        assert!(reloaded.redo_label().is_some());
        assert!(reloaded.redo(2).is_err());
        let redone = reloaded.redo(3).unwrap();
        assert_eq!(
            redone.value(&location, Property::Comment),
            Some("Validated entry")
        );
        assert!(redone.redo_label().is_none());
        let reloaded = Knowledge::load_at(&program, None, path.clone()).unwrap();
        assert_eq!(reloaded.revision(), 4);
        assert_eq!(
            reloaded.value(&location, Property::Comment),
            Some("Validated entry")
        );

        std::fs::remove_file(path).unwrap();
    }
}
