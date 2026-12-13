//! Answers to the calls of one extension run.
//!
//! A [`Session`] answers from the program snapshot and the knowledge snapshot of the moment the
//! command started. Edits go into a [`Batch`], and storage writes are staged in [`StagedStorage`],
//! so the extension sees its edits before they are committed and a failed run leaves no partial
//! state behind.
//!
//! Each API section implements its own `impl Session` block in a sibling module.

use crate::{
    extensions::{dialogs::DialogAnswerer, storage::StagedStorage},
    knowledge::{Batch, Knowledge, Property},
    references::Index,
    symbols,
};
use kirin_analysis::Cancellation;
use kirin_core::program::Program;
use kirin_extension_protocol::{Call, Function, Permission, PreferenceValue, Return};
use kirin_project::Origin;
use std::{collections::BTreeMap, path::Path};

/// Most items one call returns. A page can be shorter than the limit the extension asks for.
pub(crate) const PAGE: u32 = 4096;

/// State of one extension run: the snapshots it reads, its effective permissions, resolved
/// preferences, staged storage, and staged knowledge edits.
pub struct Session<'a> {
    pub(crate) program: &'a Program,
    pub(crate) references: &'a Index,
    pub(crate) knowledge: &'a Knowledge,
    effective_permissions: Vec<Permission>,
    pub(crate) preferences: BTreeMap<String, PreferenceValue>,
    pub(crate) storage: StagedStorage,
    pub(crate) batch: Batch,
    pub(crate) extension_name: String,
    pub(crate) cancel: Cancellation,
    pub(crate) dialogs: Option<DialogAnswerer<'a>>,
}

impl<'a> Session<'a> {
    /// Creates a session of the extension `extension` (its ID).
    ///
    /// Effective permissions are the intersection of `declared` (from the manifest) and `granted`
    /// (from the user's preferences), so a permission missing from the manifest is always denied.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        program: &'a Program,
        references: &'a Index,
        knowledge: &'a Knowledge,
        extension: &str,
        declared: &[Permission],
        granted: &[Permission],
        preferences: BTreeMap<String, PreferenceValue>,
        extensions_folder: &Path,
    ) -> Self {
        let effective_permissions = declared
            .iter()
            .copied()
            .filter(|permission| granted.contains(permission))
            .collect();
        let namespace = format!("extension.{extension}");
        let storage = StagedStorage::load(
            extensions_folder,
            extension,
            knowledge.extension_payload(&namespace),
        );
        Self {
            program,
            references,
            knowledge,
            effective_permissions,
            preferences,
            storage,
            batch: Batch::new(Origin::Extension(extension.to_owned())),
            extension_name: extension.to_owned(),
            cancel: Cancellation::default(),
            dialogs: None,
        }
    }

    /// Attaches a dialog answerer, extension display name, and cancellation handle for RFC 0009.
    pub fn with_dialogs(
        mut self,
        extension_name: impl Into<String>,
        cancel: Cancellation,
        dialogs: DialogAnswerer<'a>,
    ) -> Self {
        self.extension_name = extension_name.into();
        self.cancel = cancel;
        self.dialogs = Some(dialogs);
        self
    }

    /// Returns `true` if `permission` was both declared by the manifest and granted by the user.
    pub(crate) fn has_permission(&self, permission: Permission) -> bool {
        self.effective_permissions.contains(&permission)
    }

    /// Returns the staged knowledge edits and staged storage of the run.
    pub fn into_staged(self) -> (Batch, StagedStorage) {
        (self.batch, self.storage)
    }

    /// Answers `call` by dispatching to the corresponding section service.
    pub fn answer(&mut self, call: Call) -> Return {
        match call {
            Call::Program(call) => Return::Program(self.answer_program(call)),
            Call::Functions(call) => Return::Functions(self.answer_functions(call)),
            Call::Instructions(call) => Return::Instructions(self.answer_instructions(call)),
            Call::References(call) => Return::References(self.answer_references(call)),
            Call::Annotations(call) => Return::Annotations(self.answer_annotations(call)),
            Call::Preferences(call) => Return::Preferences(self.answer_preferences(call)),
            Call::Storage(call) => Return::Storage(self.answer_storage(call)),
            Call::Dialogs(call) => Return::Dialogs(self.answer_dialogs(call)),
            Call::Types(call) => Return::Types(self.answer_types(call)),
            Call::Data(call) => Return::Data(self.answer_data(call)),
        }
    }

    // Returns the name of `address`, with the names of this run applied.
    pub(crate) fn name(&self, address: u64) -> Option<String> {
        let location = self.program.location(address);
        match self.batch.value(&location, Property::Name) {
            Some(Some(name)) => Some(name.to_owned()),
            // The run removed the user's name, so the analysis name shows again.
            Some(None) => symbols::name(self.program, None, address).map(str::to_owned),
            None => symbols::name(self.program, Some(self.knowledge), address).map(str::to_owned),
        }
    }

    pub(crate) fn function(&self, function: &kirin_core::program::Function) -> Function {
        Function {
            entry: function.start,
            name: self
                .name(function.start)
                .unwrap_or_else(|| function.name.clone()),
            extent: function.start..function.end,
            noreturn: function.noreturn,
        }
    }
}
