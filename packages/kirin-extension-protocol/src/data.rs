//! Messages for the `data` section (RFC 0013).

use crate::common::CallError;
use serde::{Deserialize, Serialize};
use std::ops::Range;

/// Call of the `data` section.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Call {
    Classifications {
        start: u64,
        limit: u32,
    },
    ClassificationAt(u64),
    Classify {
        range: Range<u64>,
        kind: Classification,
    },
    DefineData {
        address: u64,
        kind: DataType,
    },
}

/// Answer to a `data` [`Call`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Return {
    Classifications(Vec<ClassifiedRange>),
    Classification(Option<ClassifiedRange>),
    Classified(Result<(), CallError>),
    Defined(Result<Range<u64>, CallError>),
}

/// Fixed-size scalar value type.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Scalar {
    U8,
    U16,
    U32,
    U64,
    I8,
    I16,
    I32,
    I64,
    F32,
    F64,
    Pointer,
}

/// Character encoding of a string item.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StringEncoding {
    Ascii,
    Utf8,
    Utf16,
    Utf32,
}

/// Consecutive elements of a scalar type.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArrayType {
    pub element: Scalar,
    pub count: u32,
}

/// One or more consecutive values of a named user type.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TypedData {
    pub type_name: String,
    pub count: u32,
}

/// Type of a classified data item.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DataType {
    Scalar(Scalar),
    Array(ArrayType),
    StringData(StringEncoding),
    Typed(TypedData),
}

/// Classification of a mapped byte range.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Classification {
    Code,
    Undefined,
    Data(DataType),
}

/// One classified byte range in the program.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClassifiedRange {
    pub range: Range<u64>,
    pub kind: Classification,
}
