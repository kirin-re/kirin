//! Messages for the `types` section (RFC 0013).

use crate::common::CallError;
use serde::{Deserialize, Serialize};

/// Maximum UTF-8 byte length of a single `define-types` C source payload (256 KiB).
pub const MAX_TYPE_SOURCE_BYTES: usize = 256 * 1024;

/// Call of the `types` section.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Call {
    Types { after: String, limit: u32 },
    GetType(String),
    DefineTypes(String),
    RemoveType(String),
}

/// Answer to a `types` [`Call`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Return {
    Types(Vec<TypeSummary>),
    Type(Option<TypeDefinition>),
    Defined(Result<Vec<String>, CallError>),
    Removed(Result<(), CallError>),
}

/// High-level category of a user type.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TypeKind {
    Struct,
    Union,
    Enum,
    Typedef,
    Function,
}

/// One field of a struct or union.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StructField {
    pub name: String,
    pub offset: u64,
    pub size: Option<u64>,
    pub type_name: String,
    pub comment: String,
}

/// Body of a struct or union type.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordBody {
    pub size: u64,
    pub fields: Vec<StructField>,
}

/// One named member of an enum.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnumMember {
    pub name: String,
    pub value: i64,
    pub comment: String,
}

/// Body of an enum type.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnumBody {
    pub size: u8,
    pub signed: bool,
    pub flags: bool,
    pub members: Vec<EnumMember>,
}

/// Structured definition body mirroring `kirin_core::types::TypeKind`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TypeBody {
    Struct(RecordBody),
    Union(RecordBody),
    Enum(EnumBody),
    Typedef(String),
    Function(String),
}

/// Summary returned when paging through the type table.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TypeSummary {
    pub name: String,
    pub kind: TypeKind,
    pub size: Option<u64>,
    pub align: Option<u64>,
}

/// Full definition of one user type.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TypeDefinition {
    pub name: String,
    pub size: Option<u64>,
    pub align: Option<u64>,
    pub comment: String,
    pub body: TypeBody,
    pub c_source: String,
}
