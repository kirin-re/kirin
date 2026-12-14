//! Names of the undo steps that knowledge edits create.
//!
//! Each transaction of a project is stored with the JSON of an [`Action`] as its label. The text of
//! the Undo and Redo items is formatted from it when they are shown, so a project edited in one
//! language shows its history in the current interface language.

use serde::{Deserialize, Serialize};

use super::Property;

/// User action that one undo step reverts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "kebab-case")]
pub enum Action {
    /// Sets or clears a name, comment, or function comment.
    Annotate {
        property: Property,
    },
    EditLocalComment,
    RenameLocal,
    EditPrototype,
    EditLocalDeclaration,
    ChangeLocalType,
    ClearLocalType,
    SplitVariable,
    ForceUnionField,
    ClearUnionField,
    OverrideCallSignature,
    RemoveCallSignature,
    DisplayConstant,
    /// Starts disassembly at an address.
    Disassemble,
    EditMemoryBlocks,
    RestoreMemoryLayout,
    DisassembleBytes,
    UndefineBytes,
    DefineData,
    RestoreAnalysis,
    CreateFunction,
    EditFunction,
    DeleteFunction,
    RestoreFunction,
    /// Sets the language of the decompiler, or `None` for the automatic language.
    DecompileAs {
        language: Option<String>,
    },
    /// Applies an existing project type to a recovered record.
    UseType {
        name: String,
    },
    /// Adds a recovered record to the project types.
    AdoptType {
        name: String,
    },
    AddType,
    CreateType {
        name: String,
    },
    /// Deletes a type and removes it from the `untyped` data items that used it.
    DeleteType {
        name: String,
        untyped: usize,
    },
    DuplicateType {
        name: String,
    },
    EditType {
        name: String,
    },
    RenameType {
        name: String,
    },
    ResizeType {
        name: String,
    },
    DescribeType {
        name: String,
    },
    TruncateType {
        name: String,
    },
    PackType {
        name: String,
    },
    EditTypeAsC {
        name: String,
    },
    EditTypesAsC {
        count: usize,
    },
    ImportTypes {
        count: usize,
        source: String,
    },
    /// Fills a structure from the accesses of a function.
    FillType {
        name: String,
        function: String,
    },
    AddField {
        name: String,
    },
    MoveField {
        name: String,
    },
    RetypeField {
        name: String,
    },
    RenameField {
        from: String,
        to: String,
    },
    CommentField {
        name: String,
    },
    AddMember {
        name: String,
    },
    EditMember {
        name: String,
    },
    /// Removes one field or member.
    RemoveItem {
        name: String,
    },
    RemoveFields {
        count: usize,
    },
    RemoveMembers {
        count: usize,
    },
    /// Applies the changes of one command of an extension.
    RunExtension {
        /// Name of the extension.
        extension: String,
        /// Label of the command.
        command: String,
    },
    ExtensionTransaction {
        extension: String,
        label: String,
    },
}

impl Action {
    /// Returns the label that the project stores for the transaction.
    pub fn stored(&self) -> String {
        serde_json::to_string(self).expect("actions serialize")
    }

    /// Returns the text of a stored label in the interface language.
    ///
    /// A label that is not an action, such as one from a project of another Kirin build, is shown
    /// as a generic edit.
    pub fn text_of(stored: &str) -> String {
        match serde_json::from_str::<Action>(stored) {
            Ok(action) => action.text(),
            Err(_) => tr!("action-unknown"),
        }
    }

    /// Returns the action's name in the interface language (e.g. "rename local variable").
    ///
    /// The name starts in lowercase in English, because it follows "Undo" or "Redo".
    pub fn text(&self) -> String {
        match self {
            Self::Annotate { property } => match property {
                Property::Name => tr!("action-edit-name"),
                Property::Comment => tr!("action-edit-comment"),
                Property::FunctionComment => tr!("action-edit-function-comment"),
            },
            Self::EditLocalComment => tr!("action-edit-local-comment"),
            Self::RenameLocal => tr!("action-rename-local"),
            Self::EditPrototype => tr!("action-edit-prototype"),
            Self::EditLocalDeclaration => tr!("action-edit-local-declaration"),
            Self::ChangeLocalType => tr!("action-change-local-type"),
            Self::ClearLocalType => tr!("action-clear-local-type"),
            Self::SplitVariable => tr!("action-split-variable"),
            Self::ForceUnionField => tr!("action-force-union-field"),
            Self::ClearUnionField => tr!("action-clear-union-field"),
            Self::OverrideCallSignature => tr!("action-override-call-signature"),
            Self::RemoveCallSignature => tr!("action-remove-call-signature"),
            Self::DisplayConstant => tr!("action-display-constant"),
            Self::Disassemble => tr!("action-disassemble"),
            Self::EditMemoryBlocks => tr!("action-edit-memory-blocks"),
            Self::RestoreMemoryLayout => tr!("action-restore-memory-layout"),
            Self::DisassembleBytes => tr!("action-disassemble-bytes"),
            Self::UndefineBytes => tr!("action-undefine-bytes"),
            Self::DefineData => tr!("action-define-data"),
            Self::RestoreAnalysis => tr!("action-restore-analysis"),
            Self::CreateFunction => tr!("action-create-function"),
            Self::EditFunction => tr!("action-edit-function"),
            Self::DeleteFunction => tr!("action-delete-function"),
            Self::RestoreFunction => tr!("action-restore-function"),
            Self::DecompileAs { language: None } => tr!("action-decompile-automatic"),
            Self::DecompileAs {
                language: Some(language),
            } => tr!("action-decompile-as", language = language.as_str()),
            Self::UseType { name } => tr!("action-use-type", name = name.as_str()),
            Self::AdoptType { name } => tr!("action-adopt-type", name = name.as_str()),
            Self::AddType => tr!("action-add-type"),
            Self::CreateType { name } => tr!("action-create-type", name = name.as_str()),
            Self::DeleteType { name, untyped } => tr!(
                "action-delete-type",
                name = name.as_str(),
                untyped = *untyped
            ),
            Self::DuplicateType { name } => tr!("action-duplicate-type", name = name.as_str()),
            Self::EditType { name } => tr!("action-edit-type", name = name.as_str()),
            Self::RenameType { name } => tr!("action-rename-type", name = name.as_str()),
            Self::ResizeType { name } => tr!("action-resize-type", name = name.as_str()),
            Self::DescribeType { name } => tr!("action-describe-type", name = name.as_str()),
            Self::TruncateType { name } => tr!("action-truncate-type", name = name.as_str()),
            Self::PackType { name } => tr!("action-pack-type", name = name.as_str()),
            Self::EditTypeAsC { name } => tr!("action-edit-type-as-c", name = name.as_str()),
            Self::EditTypesAsC { count } => tr!("action-edit-types-as-c", count = *count),
            Self::ImportTypes { count, source } => {
                tr!(
                    "action-import-types",
                    count = *count,
                    source = source.as_str()
                )
            }
            Self::FillType { name, function } => tr!(
                "action-fill-type",
                name = name.as_str(),
                function = function.as_str()
            ),
            Self::AddField { name } => tr!("action-add-field", name = name.as_str()),
            Self::MoveField { name } => tr!("action-move-field", name = name.as_str()),
            Self::RetypeField { name } => tr!("action-retype-field", name = name.as_str()),
            Self::RenameField { from, to } => {
                tr!(
                    "action-rename-field",
                    from = from.as_str(),
                    to = to.as_str()
                )
            }
            Self::CommentField { name } => tr!("action-comment-field", name = name.as_str()),
            Self::AddMember { name } => tr!("action-add-member", name = name.as_str()),
            Self::EditMember { name } => tr!("action-edit-member", name = name.as_str()),
            Self::RemoveItem { name } => tr!("action-remove-item", name = name.as_str()),
            Self::RemoveFields { count } => tr!("action-remove-fields", count = *count),
            Self::RemoveMembers { count } => tr!("action-remove-members", count = *count),
            Self::RunExtension { extension, command } => tr!(
                "action-run-extension",
                extension = extension.as_str(),
                command = command.as_str()
            ),
            Self::ExtensionTransaction { extension, label } => {
                format!("{label} ({extension})")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_actions_show_their_text() {
        let action = Action::ImportTypes {
            count: 1,
            source: "types.h".into(),
        };
        assert_eq!(
            Action::text_of(&action.stored()),
            "import 1 type from types.h"
        );
        let action = Action::RemoveFields { count: 3 };
        assert_eq!(Action::text_of(&action.stored()), "remove 3 fields");
        assert_eq!(Action::text_of("Edit name"), "edit");
    }
}
