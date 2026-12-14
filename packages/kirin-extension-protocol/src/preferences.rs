//! Messages and manifest types for the `preferences` interface.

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

/// Filesystem access level for a `directory` preference.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FsAccess {
    Read,
    ReadWrite,
}

/// User-chosen host directory mounted at `/kirin/<key>`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectoryPreference {
    pub access: FsAccess,
    pub default: Option<String>,
}

/// User-configured HTTP(S) URL whose host is authorized for `wasi:http`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UrlPreference {
    pub default: Option<String>,
}

/// Type and default value of a declared preference.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum PreferenceKind {
    Toggle(bool),
    Number(NumberPreference),
    Decimal(DecimalPreference),
    Text(String),
    Choice(ChoicePreference),
    Directory(DirectoryPreference),
    Url(UrlPreference),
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
    Directory(Option<String>),
    Url(Option<String>),
}

/// Call of the `preferences` interface.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Call {
    Get(String),
}

/// Answer to a `preferences` [`Call`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Return {
    Value(Option<PreferenceValue>),
}
