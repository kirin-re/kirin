//! Messages and manifest types for the `preferences` section (RFC 0012).

use serde::{Deserialize, Serialize};

/// One selectable option of a choice preference.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChoiceOption {
    pub value: String,
    pub label: String,
}

/// Integer preference with optional bounds and step.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NumberPreference {
    pub default: i64,
    pub min: Option<i64>,
    pub max: Option<i64>,
    pub step: Option<u64>,
}

/// Floating-point preference with optional bounds and step.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DecimalPreference {
    pub default: f64,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub step: Option<f64>,
}

/// Choice preference with a default value and list of options.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChoicePreference {
    pub default: String,
    pub options: Vec<ChoiceOption>,
}

/// Type and default value of a declared preference.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum PreferenceKind {
    Toggle(bool),
    Number(NumberPreference),
    Decimal(DecimalPreference),
    Text(String),
    Choice(ChoicePreference),
}

/// Preference declared in an extension's manifest.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Preference {
    pub key: String,
    pub label: String,
    pub description: String,
    pub kind: PreferenceKind,
}

/// Current value of a declared preference.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum PreferenceValue {
    Toggle(bool),
    Number(i64),
    Decimal(f64),
    Text(String),
    Choice(String),
}

/// Call of the `preferences` section.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Call {
    Get(String),
}

/// Answer to a `preferences` [`Call`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Return {
    Value(Option<PreferenceValue>),
}
