//! Messages for the `decompiler` section (RFC 0014).

use crate::common::CallError;
use serde::{Deserialize, Serialize};
use std::ops::Range;

/// Call of the `decompiler` section.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Call {
    Decompile {
        entry: u64,
        options: DecompileOptions,
    },
    Language(u64),
    RenameLocal {
        entry: u64,
        selector: String,
        name: String,
    },
    SetLocalType {
        entry: u64,
        selector: String,
        c_type: Option<String>,
    },
    SetLocalComment {
        entry: u64,
        selector: String,
        comment: String,
    },
    SetCallSignature {
        entry: u64,
        call_address: u64,
        prototype: Option<String>,
    },
    SetLanguage {
        entry: u64,
        language: Option<OutputLanguage>,
    },
}

/// Answer to a `decompiler` [`Call`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Return {
    Decompiled(Result<Decompilation, DecompileError>),
    Language(Option<OutputLanguage>),
    Edited(Result<(), CallError>),
}

/// Output language of the decompiler.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum OutputLanguage {
    C,
    Rust,
    Go,
}

/// Options controlling a `decompile` call.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecompileOptions {
    pub language: Option<OutputLanguage>,
    pub include_tokens: bool,
}

/// Semantic category of a decompiler token.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TokenKind {
    Syntax,
    Variable,
    Op,
    Function,
    TypeName,
    Field,
    Comment,
    Label,
    Value,
}

/// Kind of declaration a token belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeclarationKind {
    Local,
    Param,
    ReturnValue,
    Function,
}

/// Integer constant printed as a token.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConstantValue {
    pub address: u64,
    pub value: u64,
    pub size: u32,
}

/// Call expression a token belongs to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallSite {
    pub address: u64,
    pub prototype: String,
}

/// One semantic token in [`Decompilation::code`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Token {
    pub start: u32,
    pub end: u32,
    pub kind: TokenKind,
    pub address: Option<u64>,
    pub callee: Option<u64>,
    pub variable: Option<u32>,
    pub declaration: Option<DeclarationKind>,
    pub type_name: Option<String>,
    pub field: Option<i64>,
    pub global: Option<u64>,
    pub constant: Option<ConstantValue>,
    pub call: Option<CallSite>,
}

/// Instruction addresses contributing to one 1-based line of `code`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LineMapping {
    pub line: u32,
    pub addresses: Vec<u64>,
}

/// Local variable or parameter reported by the decompiler.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Variable {
    pub selector: String,
    pub name: String,
    pub kind: String,
    pub arg_index: Option<u64>,
    pub stack_offset: Option<i64>,
    pub size: u64,
    pub line_numbers: Vec<u32>,
    pub addresses: Vec<u64>,
    pub type_name: Option<String>,
}

/// Type recovered or used by the engine for this function.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveredType {
    pub name: String,
    pub definition: String,
    pub size: u64,
}

/// Complete decompilation output of one function.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Decompilation {
    pub entry: u64,
    pub name: String,
    pub language: OutputLanguage,
    pub code: String,
    pub body: Vec<Range<u64>>,
    pub line_mappings: Vec<LineMapping>,
    pub variables: Vec<Variable>,
    pub tokens: Vec<Token>,
    pub recovered_types: Vec<RecoveredType>,
    pub warnings: Vec<String>,
}

/// Reason a `decompile` call failed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DecompileError {
    NotAFunction,
    Unavailable(String),
    Failed(String),
}
