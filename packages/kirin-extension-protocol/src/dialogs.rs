//! `dialogs` API interface: modal dialogs and user-chosen file pickers.

use crate::{
    common::CallError,
    ui::{ButtonStyle, Field, FieldValue},
};
use serde::{Deserialize, Serialize};

/// Button shown in [`Call::Confirm`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfirmButton {
    pub label: String,
    pub style: ButtonStyle,
}

/// Declarative form dialog.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Form {
    pub title: String,
    /// Optional validation error shown above the fields when re-prompting.
    pub error: Option<String>,
    pub fields: Vec<Field>,
}

/// File chosen by the user in [`Call::OpenFile`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DialogFile {
    /// Base file name, without any directory path.
    pub name: String,
    pub content: Vec<u8>,
}

/// Call in the `dialogs` interface.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Call {
    Confirm {
        title: String,
        message: String,
        buttons: Vec<ConfirmButton>,
    },
    Input {
        title: String,
        label: String,
        initial: String,
    },
    Choose {
        title: String,
        items: Vec<String>,
        multiple: bool,
    },
    Form(Form),
    OpenFile {
        title: String,
        extensions: Vec<String>,
    },
    SaveFile {
        title: String,
        name: String,
        content: Vec<u8>,
    },
}

/// Answer to a `dialogs` [`Call`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Return {
    Confirm(Result<Option<u32>, CallError>),
    Input(Option<String>),
    Choose(Result<Option<Vec<u32>>, CallError>),
    Form(Result<Option<Vec<FieldValue>>, CallError>),
    OpenFile(Result<Option<DialogFile>, CallError>),
    SaveFile(Result<bool, CallError>),
}
