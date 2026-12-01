//! Decompiler text and sparse engine-supplied mappings. Offsets are UTF-8 bytes.
pub mod identifiers;
use crate::Location;
use serde::{Deserialize, Serialize};
use std::ops::Range;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DecompilerOutput {
    pub function: Location,
    pub revision: u64,
    pub name: String,
    pub code: String,
    #[serde(default = "default_language")]
    pub language: String,
    pub mappings: Vec<LineMapping>,
    /// Engine-reported, possibly discontiguous body; excludes intervening code.
    #[serde(default)]
    pub body: Vec<Range<u64>>,
    #[serde(default)]
    pub variables: Vec<Variable>,
    #[serde(default)]
    pub comments: Vec<CommentSpan>,
    pub warnings: Vec<String>,
    /// Composite, enum and alias types the function's C names, including
    /// recovered `struct_N` records.
    #[serde(default)]
    pub types: Vec<EngineType>,
    /// Requested type knowledge the engine did not apply.
    #[serde(default)]
    pub rejected: Vec<Rejection>,
    /// What each piece of `code` stands for, as the engine printed it, in
    /// order. Empty when the engine could not give an exact map; then the
    /// text is all there is.
    #[serde(default)]
    pub tokens: Vec<Token>,
    #[serde(skip)]
    pub identifiers: identifiers::Identifiers,
}

impl DecompilerOutput {
    /// Keep `tokens` on the text after `range` of `code` is replaced by `len`
    /// bytes: a token containing `range` stands for the same thing under its
    /// new spelling, later ones move, overlapping ones go. Call it with the
    /// old range, before replacing the text.
    pub fn shift_tokens(&mut self, range: Range<usize>, len: usize) {
        self.tokens.retain_mut(|token| {
            // Text inserted at a token's edge is beside it, not part of it.
            let inside = token.range.start <= range.start
                && range.end <= token.range.end
                && (!range.is_empty()
                    || (token.range.start < range.start && range.start < token.range.end));
            if inside {
                token.range = token.range.start..token.range.end - range.len() + len;
            } else if token.range.start >= range.end {
                token.range =
                    token.range.start - range.len() + len..token.range.end - range.len() + len;
            } else if token.range.end > range.start {
                return false;
            }
            true
        });
    }
}

/// One token of the engine's text: `range` (bytes of `DecompilerOutput::code`)
/// reads exactly `text`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Token {
    pub range: Range<usize>,
    pub kind: TokenKind,
    /// The instruction the token stands for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<u64>,
    /// A called function's entry, on its name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub callee: Option<u64>,
    /// Index into `DecompilerOutput::variables`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variable: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declaration: Option<Declaration>,
    /// A type token's type; a field token's owning type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ty: Option<String>,
    /// A field's identity in its owner: the byte offset in a structure, the
    /// member's position in a union.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<i64>,
    /// The global data a variable token names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub global: Option<u64>,
    /// On a variable token whose variable merged values that could stand
    /// apart, the split that separates its value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub split: Option<Split>,
    /// On a field token of a union, the edge whose field can be forced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub union_edge: Option<UnionEdge>,
    /// On a token printing an integer constant, the constant.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub constant: Option<Constant>,
    /// On every token of a call expression, the call.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub call: Option<CallSite>,
}

/// A call the code makes: its instruction and the prototype the decompiler
/// reads it with, as C (the callee's, an override, or else the call's own
/// arguments and result).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallSite {
    pub address: u64,
    pub prototype: String,
}

/// An integer constant the code prints: the instruction that reads it, its
/// value and its size in bytes, which name it for "Display As".
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Constant {
    pub address: u64,
    pub value: u64,
    pub size: u32,
}

impl Constant {
    /// Whether `language` has a valid character literal for this constant,
    /// as the engine prints one: printable ASCII or NUL, tab, line feed or
    /// carriage return; in Rust only at one byte, where `b'A'` is a `u8`.
    pub fn has_character(&self, language: OutputLanguage) -> bool {
        let ascii = (0x20..0x7f).contains(&self.value) || matches!(self.value, 0 | 9 | 10 | 13);
        ascii && (language != OutputLanguage::Rust || self.size == 1)
    }
    /// The `format` directive that prints this constant as `display`.
    pub fn directive(&self, display: &Display) -> String {
        format!(
            "format 0x{:x} {} 0x{:x}",
            self.address,
            display.word(),
            self.value
        )
    }
}

/// How the user asked a constant to print (Binary Ninja's "Display As"):
/// a format, or an enumeration whose member names spell it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DisplayAs {
    Hex,
    Decimal,
    Octal,
    Binary,
    Character,
    Enumeration(crate::types::TypeId),
}

impl DisplayAs {
    /// What the engine prints for `constant` in `types`; `None` for an
    /// enumeration that is gone or names no member for the value.
    pub fn display(&self, types: &crate::types::TypeTable, constant: &Constant) -> Option<Display> {
        Some(match self {
            Self::Hex => Display::Hex,
            Self::Decimal => Display::Decimal,
            Self::Octal => Display::Octal,
            Self::Binary => Display::Binary,
            Self::Character => Display::Character,
            Self::Enumeration(id) => {
                Display::Names(types.enum_names(*id, constant.value, constant.size)?)
            }
        })
    }
}

/// How a constant prints, as the engine is told.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Display {
    Hex,
    Decimal,
    Octal,
    Binary,
    Character,
    /// An equate's names: `A`, `A|B`, `~A` (see `TypeTable::enum_names`).
    Names(String),
}

impl Display {
    /// The `format` directive's word.
    pub fn word(&self) -> String {
        match self {
            Self::Hex => "hex".into(),
            Self::Decimal => "dec".into(),
            Self::Octal => "oct".into(),
            Self::Binary => "bin".into(),
            // An ASCII literal valid in the output language (`'A'`, `b'A'`).
            Self::Character => "char:ascii".into(),
            Self::Names(names) => format!("equate:{names}"),
        }
    }
}

/// One value of a merged variable, which a split makes a variable of its
/// own (Ghidra's "Split Out As New Variable"): the engine's data-flow hash
/// of the value, the instruction the hash is anchored at, and the value's
/// size. Every token of the values that must stay together names the same
/// split.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Split {
    pub address: u64,
    pub hash: u64,
    pub size: u32,
}

impl Split {
    /// How a split the engine did not apply is named among its rejections.
    pub fn directive(&self) -> String {
        format!("split at 0x{:x}", self.address)
    }
}

/// Where code reads a union through one of its fields, which another field
/// can replace (Ghidra's "Force Union Field"): the engine's data-flow hash of
/// the op and slot that read it, the instruction the hash is anchored at, the
/// union, and its fields' names in order.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct UnionEdge {
    pub address: u64,
    pub hash: u64,
    pub union: String,
    pub fields: Vec<String>,
}

impl UnionEdge {
    /// This edge read through field `field` (an index into `fields`).
    pub fn force(&self, field: usize) -> UnionField {
        UnionField {
            address: self.address,
            hash: self.hash,
            union: self.union.clone(),
            field: field as u32,
        }
    }
}

/// A union field forced at an edge (see [`UnionEdge`]).
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct UnionField {
    pub address: u64,
    pub hash: u64,
    pub union: String,
    pub field: u32,
}

impl UnionField {
    /// Whether this forces a field at `edge`.
    pub fn at(&self, edge: &UnionEdge) -> bool {
        self.address == edge.address && self.hash == edge.hash
    }
    /// How a forced field the engine did not apply is named among its
    /// rejections.
    pub fn directive(&self) -> String {
        format!("union field of {} at 0x{:x}", self.union, self.address)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TokenKind {
    Syntax,
    Variable,
    Op,
    #[serde(rename = "funcname")]
    Function,
    Type,
    Field,
    Comment,
    Label,
    Value,
}

/// Which declaration a token belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Declaration {
    Local,
    Param,
    Return,
    Function,
}

/// Exact displayed body of a project comment, excluding comment delimiters.
/// The address comes from the applied annotation, never from text matching.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommentSpan {
    pub address: u64,
    pub range: Range<usize>,
    #[serde(default)]
    pub kind: CommentKind,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CommentKind {
    #[default]
    Statement,
    Function,
    Local {
        selector: String,
    },
}

/// Engine-reported variable evidence, scoped to one function/result. A printed
/// name is a selector for this result, not a durable identity across reanalysis.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Variable {
    pub name: String,
    pub kind: String,
    pub arg_index: Option<u64>,
    pub stack_offset: Option<i64>,
    pub size: u64,
    pub line_numbers: Vec<usize>,
    pub addresses: Vec<u64>,
    /// The engine's type for the variable, such as `struct_2 *`.
    #[serde(default, rename = "type", skip_serializing_if = "Option::is_none")]
    pub ty: Option<String>,
}

/// Requested user knowledge for a single explicitly selected function.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Annotation {
    RenameLocal {
        selector: String,
        name: String,
    },
    Comment {
        address: u64,
        text: String,
    },
    /// A local's type, by the name the output prints it with. An advisory
    /// one (from debug info) whose local an earlier retype merged away is
    /// dropped silently rather than reported.
    Retype {
        selector: String,
        declaration: String,
        advisory: bool,
    },
    /// The decompiled function's signature.
    Prototype {
        declaration: String,
    },
    /// Another function's signature (one the decompiled function calls).
    PrototypeAt {
        address: u64,
        declaration: String,
    },
    /// A global's type, as `T name` with the global's name.
    GlobalType {
        address: u64,
        declaration: String,
    },
    /// A value split out of its variable.
    Split(Split),
    /// A union field forced where code reads the union.
    UnionField(UnionField),
    /// How a constant prints.
    DisplayAs {
        constant: Constant,
        display: Display,
    },
    /// The prototype one call of the decompiled function is read with
    /// (Binary Ninja's "Override Call Type").
    CallSignature {
        address: u64,
        declaration: String,
    },
}
impl Annotation {
    /// Type knowledge the engine may decline without making the result wrong:
    /// it is reported, and the function decompiles without it.
    pub fn soft(&self) -> bool {
        !matches!(self, Self::RenameLocal { .. } | Self::Comment { .. })
    }
}

/// A type the engine used or recovered for a function, as C.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineType {
    pub name: String,
    pub definition: String,
    pub size: u64,
}

/// Type knowledge the engine declined, with its reason.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rejection {
    pub directive: String,
    pub detail: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LineMapping {
    /// One-based source line, as reported by the engine.
    pub line: usize,
    /// Several instructions can contribute to one line. These are not token mappings.
    pub addresses: Vec<u64>,
}

fn default_language() -> String {
    "c".into()
}

/// The language the decompiler prints a function in. The engine follows
/// the binary when none is chosen: Rust for an image with Rust in it, C
/// otherwise (C++ prints as C).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OutputLanguage {
    C,
    Rust,
    Go,
}
impl OutputLanguage {
    pub const ALL: [Self; 3] = [Self::C, Self::Rust, Self::Go];
    /// The engine's name, also stored in projects and reported in results.
    pub fn id(self) -> &'static str {
        match self {
            Self::C => "c",
            Self::Rust => "rust",
            Self::Go => "go",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::C => "C",
            Self::Rust => "Rust",
            Self::Go => "Go",
        }
    }
    pub fn parse(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|language| language.id() == id)
    }
}

impl DecompilerOutput {
    pub fn contains_address(&self, address: u64) -> bool {
        if self.body.is_empty() {
            self.mappings
                .iter()
                .any(|mapping| mapping.addresses.contains(&address))
        } else {
            self.body.iter().any(|range| range.contains(&address))
        }
    }
    pub fn line_range(&self, line: usize) -> Option<Range<usize>> {
        let mut start = 0;
        for (index, text) in self.code.split_inclusive('\n').enumerate() {
            let end = start + text.trim_end_matches(['\n', '\r']).len();
            if index + 1 == line {
                return Some(start..end);
            }
            start += text.len();
        }
        None
    }

    pub fn mapped_ranges(&self, address: u64) -> Vec<Range<usize>> {
        let mut ranges: Vec<_> = self
            .mappings
            .iter()
            .filter(|m| m.addresses.contains(&address))
            .filter_map(|m| self.line_range(m.line))
            .collect();
        ranges.extend(
            self.comments
                .iter()
                .filter(|c| c.address == address)
                .map(|c| c.range.clone()),
        );
        ranges.sort_by_key(|range| range.start);
        ranges.dedup();
        ranges
    }

    /// Highlight only lines with engine mappings inside the selected address span.
    pub fn ranges_for_selection(&self, selection: &crate::Selection) -> Vec<Range<usize>> {
        let location = selection.location();
        if location.image != self.function.image
            || location.address_space != self.function.address_space
        {
            return Vec::new();
        }
        let mut ranges: Vec<_> = self
            .mappings
            .iter()
            .filter(|mapping| {
                mapping
                    .addresses
                    .iter()
                    .any(|address| selection.contains(*address))
            })
            .filter_map(|mapping| self.line_range(mapping.line))
            .collect();
        ranges.extend(
            self.comments
                .iter()
                .filter(|comment| selection.contains(comment.address))
                .map(|comment| comment.range.clone()),
        );
        ranges.sort_by_key(|range| range.start);
        ranges.dedup();
        ranges
    }

    /// Returns all mapped instructions for a text selection, without inventing an exact match.
    pub fn addresses_for_selection(&self, selection: Range<usize>) -> Vec<u64> {
        let mut addresses = Vec::new();
        for comment in &self.comments {
            let overlaps = if selection.is_empty() {
                comment.range.start <= selection.start && selection.start <= comment.range.end
            } else {
                comment.range.start < selection.end && selection.start < comment.range.end
            };
            if overlaps {
                addresses.push(comment.address);
            }
        }
        for mapping in &self.mappings {
            let Some(line) = self.line_range(mapping.line) else {
                continue;
            };
            let overlaps = if selection.is_empty() {
                line.start <= selection.start && selection.start <= line.end
            } else {
                line.start < selection.end && selection.start < line.end
            };
            if overlaps {
                addresses.extend(&mapping.addresses);
            }
        }
        addresses.sort_unstable();
        addresses.dedup();
        addresses
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tokens_follow_replacements_inside_beside_and_across_them() {
        let token = |range: Range<usize>| Token {
            range,
            kind: TokenKind::Type,
            address: None,
            callee: None,
            variable: None,
            declaration: None,
            ty: None,
            field: None,
            global: None,
            split: None,
            union_edge: None,
            constant: None,
            call: None,
        };
        // `node *p; q` with tokens `node *`, `p`, `q`.
        let mut result: DecompilerOutput = serde_json::from_value(serde_json::json!({
            "function": {"image": "i", "address_space": "ram", "virtual_address": 0},
            "revision": 0, "name": "f", "language": "c", "code": "node *p; q",
            "warnings": [], "comments": [], "variables": [], "mappings": [],
        }))
        .unwrap();
        result.tokens = vec![token(0..6), token(6..7), token(9..10)];
        // Inside one: `node` becomes `list_node`.
        result.shift_tokens(0..4, 9);
        assert_eq!(result.tokens[0].range, 0..11);
        assert_eq!(result.tokens[1].range, 11..12);
        // At a token's edge: beside it, moving what follows.
        result.shift_tokens(11..11, 2);
        assert_eq!(result.tokens[0].range, 0..11);
        assert_eq!(result.tokens[1].range, 13..14);
        // Across two tokens: both go.
        result.shift_tokens(10..14, 1);
        assert_eq!(result.tokens.len(), 1);
        assert_eq!(result.tokens[0].range, 13..14);
    }

    #[test]
    fn sparse_many_to_many_mappings_use_byte_offsets() {
        let code = DecompilerOutput {
            rejected: Vec::new(),
            tokens: Vec::new(),
            types: Vec::new(),
            body: Vec::new(),
            identifiers: Default::default(),
            function: Location {
                image: "test".into(),
                address_space: "ram".into(),
                virtual_address: 10,
            },
            revision: 1,
            name: "example".into(),
            language: "c".into(),
            code: "// λ\nreturn x;\n}\n".into(),
            warnings: vec![],
            comments: vec![],
            variables: vec![],
            mappings: vec![
                LineMapping {
                    line: 2,
                    addresses: vec![10, 12],
                },
                LineMapping {
                    line: 3,
                    addresses: vec![12],
                },
            ],
        };
        assert_eq!(code.mapped_ranges(12), vec![6..15, 16..17]);
        assert!(code.addresses_for_selection(0..5).is_empty());
        assert_eq!(code.addresses_for_selection(7..7), vec![10, 12]);
        assert_eq!(code.addresses_for_selection(7..17), vec![10, 12]);
        assert!(code.mapped_ranges(11).is_empty());
        let start = Location {
            virtual_address: 10,
            ..code.function.clone()
        };
        assert_eq!(
            code.ranges_for_selection(&crate::Selection::Range {
                start: start.clone(),
                length: 3
            }),
            vec![6..15, 16..17]
        );
        assert_eq!(
            code.ranges_for_selection(&crate::Selection::Range {
                start: start.clone(),
                length: 2
            }),
            vec![6..15]
        );
        assert!(
            code.ranges_for_selection(&crate::Selection::Range {
                start: start.clone(),
                length: 0
            })
            .is_empty()
        );
        let foreign = Location {
            image: "other".into(),
            ..start
        };
        assert!(
            code.ranges_for_selection(&crate::Selection::Range {
                start: foreign,
                length: 3
            })
            .is_empty()
        );
    }
}
