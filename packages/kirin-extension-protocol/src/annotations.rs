//! Messages for the `annotations` interface.

use crate::common::CallError;
use serde::{Deserialize, Serialize};

/// Call of the `annotations` interface.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Call {
    Annotation {
        address: u64,
        kind: AnnotationKind,
    },
    SetAnnotation {
        address: u64,
        kind: AnnotationKind,
        value: String,
    },
}

/// Answer to an `annotations` [`Call`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Return {
    Annotation(Option<String>),
    Edited(Result<(), CallError>),
}

/// Kind of free-text annotation at an address.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AnnotationKind {
    Name,
    Comment,
    FunctionComment,
}
