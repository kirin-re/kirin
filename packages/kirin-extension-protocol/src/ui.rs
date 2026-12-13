//! Shared declarative UI field types for dialogs (RFC 0009) and panels (RFC 0011).

use serde::{Deserialize, Serialize};

/// One selectable option in a [`ChoiceField`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChoiceOption {
    pub value: String,
    pub label: String,
}

/// Single-line text field.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextField {
    pub initial: String,
    pub placeholder: Option<String>,
}

/// Integer number field with optional inclusive bounds.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NumberField {
    pub initial: i64,
    pub min: Option<i64>,
    pub max: Option<i64>,
}

/// Choice (select) field with an initial value and list of options.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChoiceField {
    pub initial: String,
    pub options: Vec<ChoiceOption>,
}

/// Input kind and initial value of a form [`Field`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FieldKind {
    Text(TextField),
    Number(NumberField),
    Checkbox(bool),
    Choice(ChoiceField),
}

/// Declarative field shown in a dialog form or panel.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Field {
    pub label: String,
    pub description: Option<String>,
    pub kind: FieldKind,
}

/// Submitted value of a form field, matching the order and kind of its [`Field`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FieldValue {
    Text(String),
    Number(i64),
    Checkbox(bool),
    Choice(String),
}
