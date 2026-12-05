//! Decompiler text and sparse engine-supplied mappings. Offsets are UTF-8 bytes.

pub mod identifiers;

use crate::Location;
use serde::{Deserialize, Serialize};
use std::ops::Range;

/// Decompiled text of one function, with the engine mappings that anchor it to the program.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DecompilerOutput {
    /// Entry point of the decompiled function.
    pub function: Location,

    /// Program revision the function was decompiled from.
    pub revision: u64,
    pub name: String,
    pub code: String,

    /// Output language id, as returned by `OutputLanguage::id`.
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

    /// Composite, enum and alias types that the function names, as C.
    ///
    /// Includes records the engine recovered, such as `struct_N`.
    #[serde(default)]
    pub types: Vec<EngineType>,

    /// Requested type knowledge that the engine declined to apply.
    #[serde(default)]
    pub rejected: Vec<Rejection>,

    /// Pieces of `code` in order, each with what it stands for as the engine printed it.
    ///
    /// Empty when the engine could not give an exact map. The text is then the only
    /// information available.
    #[serde(default)]
    pub tokens: Vec<Token>,

    /// Identifier spans that Kirin resolves from the text. They are never persisted.
    #[serde(skip)]
    pub identifiers: identifiers::Identifiers,
}

impl DecompilerOutput {
    /// Updates token spans for replacing `range` of `code` with `len` bytes.
    ///
    /// - A token containing `range` keeps standing for the same thing under its new spelling.
    /// - Tokens after `range` move by the change in length.
    /// - Tokens that partly overlap `range` are removed.
    ///
    /// Takes the old range, before the text is replaced.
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

//
// MARK: Tokens
//
/// Token of the engine output, where `range` of [`DecompilerOutput::code`] reads exactly its text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Token {
    pub range: Range<usize>,
    pub kind: TokenKind,

    /// Address of the instruction the token stands for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<u64>,

    /// Entry address of the called function, on its name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub callee: Option<u64>,

    /// Index into [`DecompilerOutput::variables`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variable: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declaration: Option<Declaration>,

    /// Type name for a type token, or owning type name for a field token.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ty: Option<String>,

    /// Field identity within its owner type.
    ///
    /// Holds the byte offset for a structure field and the member position for a union.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<i64>,

    /// Address of the global data object named by a variable token.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub global: Option<u64>,

    /// Split that separates the value of this variable token into a variable of its own.
    ///
    /// Present only when the variable merged values that could stand apart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub split: Option<Split>,

    /// Edge whose field can be forced, on a field token of a union.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub union_edge: Option<UnionEdge>,

    /// Constant printed by this token, on an integer constant.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub constant: Option<Constant>,

    /// Call expression that this token belongs to, recorded on every token of the call.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub call: Option<CallSite>,
}

/// Call made by the decompiled code.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallSite {
    /// Address of the call instruction.
    pub address: u64,

    /// C prototype the decompiler reads the call with.
    ///
    /// This is the callee prototype, an override, or otherwise a prototype built from
    /// the arguments and result of the call itself.
    pub prototype: String,
}

/// Integer constant printed in decompiler output.
///
/// The instruction, value and size together identify the constant for "Display As".
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Constant {
    /// Address of the instruction that reads the constant.
    pub address: u64,
    pub value: u64,

    /// Size in bytes.
    pub size: u32,
}

impl Constant {
    /// Returns `true` if `language` has a valid character literal for this constant.
    ///
    /// Follows the literals the engine prints: printable ASCII, NUL, tab, line feed and
    /// carriage return. In Rust, only single-byte constants qualify, because `b'A'` is
    /// a `u8`.
    pub fn has_character(&self, language: OutputLanguage) -> bool {
        let ascii = (0x20..0x7f).contains(&self.value) || matches!(self.value, 0 | 9 | 10 | 13);
        ascii && (language != OutputLanguage::Rust || self.size == 1)
    }

    /// Returns the engine `format` directive that prints this constant as `display`.
    pub fn directive(&self, display: &Display) -> String {
        format!(
            "format 0x{:x} {} 0x{:x}",
            self.address,
            display.word(),
            self.value
        )
    }
}

/// Display format the user chose for a constant (Binary Ninja's "Display As").
///
/// Either a number format, or an enumeration whose member names spell the value.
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
    /// Resolves the [`Display`] the engine prints `constant` with.
    ///
    /// # Returns
    ///
    /// Returns `None` for an enumeration that no longer exists in `types` or that names
    /// no member for the value.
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

/// Constant display format, in the form sent to the engine.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Display {
    Hex,
    Decimal,
    Octal,
    Binary,
    Character,

    /// Enumeration member names, such as `A`, `A|B` or `~A`.
    ///
    /// See [`crate::types::TypeTable::enum_names`].
    Names(String),
}

impl Display {
    /// Returns the word that names this format in the engine `format` directive.
    pub fn word(&self) -> String {
        match self {
            Self::Hex => "hex".into(),
            Self::Decimal => "dec".into(),
            Self::Octal => "oct".into(),
            Self::Binary => "bin".into(),
            // ASCII literal valid in the output language (`'A'`, `b'A'`).
            Self::Character => "char:ascii".into(),
            Self::Names(names) => format!("equate:{names}"),
        }
    }
}

/// Value of a merged variable that a split makes a variable of its own.
///
/// This is Ghidra's "Split Out As New Variable". Every token of the values that must
/// stay together names the same split.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Split {
    /// Address of the instruction the hash is anchored at.
    pub address: u64,

    /// Engine data-flow hash of the value.
    pub hash: u64,

    /// Size of the value in bytes.
    pub size: u32,
}

impl Split {
    /// Returns the text that names this split in a [`Rejection`] when the engine declines it.
    pub fn directive(&self) -> String {
        format!("split at 0x{:x}", self.address)
    }
}

/// Place where code reads a union through one field that another field can replace.
///
/// Forcing a field here is Ghidra's "Force Union Field".
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct UnionEdge {
    /// Address of the instruction the hash is anchored at.
    pub address: u64,

    /// Engine data-flow hash of the operation and slot that read the union.
    pub hash: u64,

    /// Name of the union type.
    pub union: String,

    /// Field names of the union, in declaration order.
    pub fields: Vec<String>,
}

impl UnionEdge {
    /// Returns the selection that reads this edge through `field`, an index into `fields`.
    pub fn force(&self, field: usize) -> UnionField {
        UnionField {
            address: self.address,
            hash: self.hash,
            union: self.union.clone(),
            field: field as u32,
        }
    }
}

/// Union field forced at a [`UnionEdge`].
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct UnionField {
    pub address: u64,
    pub hash: u64,

    /// Name of the union type.
    pub union: String,

    /// Index into the field names of the union.
    pub field: u32,
}

impl UnionField {
    /// Returns `true` if this forces a field at `edge`.
    pub fn at(&self, edge: &UnionEdge) -> bool {
        self.address == edge.address && self.hash == edge.hash
    }

    /// Returns the text that names this field in a [`Rejection`] when the engine declines it.
    pub fn directive(&self) -> String {
        format!("union field of {} at 0x{:x}", self.union, self.address)
    }
}

/// Semantic category of a decompiler token.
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

/// Kind of declaration a token belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Declaration {
    Local,
    Param,
    Return,
    Function,
}

/// Displayed body of a project comment, excluding the comment delimiters.
///
/// The address comes from the applied annotation, never from text matching.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommentSpan {
    pub address: u64,
    pub range: Range<usize>,
    #[serde(default)]
    pub kind: CommentKind,
}

/// Place a project comment is attached to in decompiler output.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CommentKind {
    #[default]
    Statement,
    Function,

    /// Comment on the declaration of the local with this selector.
    Local {
        selector: String,
    },
}

/// Variable reported by the engine for a single decompiler result.
///
/// The printed name is a selector within this result, not a durable identity across
/// reanalysis.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Variable {
    pub name: String,
    pub kind: String,
    pub arg_index: Option<u64>,
    pub stack_offset: Option<i64>,
    pub size: u64,
    pub line_numbers: Vec<usize>,
    pub addresses: Vec<u64>,

    /// Engine type of the variable, such as `struct_2 *`.
    #[serde(default, rename = "type", skip_serializing_if = "Option::is_none")]
    pub ty: Option<String>,
}

//
// MARK: Annotations
//
/// User knowledge requested for a single decompiled function.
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

    /// Type of a local, selected by the name the output prints it with.
    ///
    /// An advisory retype comes from debug info. If an earlier retype merged its local
    /// away, it is dropped silently rather than reported.
    Retype {
        selector: String,
        declaration: String,
        advisory: bool,
    },

    /// Decompiled function's own signature.
    Prototype {
        declaration: String,
    },

    /// Signature of another function that the decompiled function calls.
    PrototypeAt {
        address: u64,
        declaration: String,
    },

    /// Type of a global, declared as `T name` with the name of the global.
    GlobalType {
        address: u64,
        declaration: String,
    },

    /// Value split out of a merged variable.
    Split(Split),

    /// Union field forced at a union access edge.
    UnionField(UnionField),

    /// Format an integer constant prints in.
    DisplayAs {
        constant: Constant,
        display: Display,
    },

    /// Prototype that a single call is read with (Binary Ninja's "Override Call Type").
    CallSignature {
        address: u64,
        declaration: String,
    },
}

impl Annotation {
    /// Returns `true` if the engine may decline this annotation without making the result wrong.
    ///
    /// A declined soft annotation is reported, and the function decompiles without it.
    pub fn soft(&self) -> bool {
        !matches!(self, Self::RenameLocal { .. } | Self::Comment { .. })
    }
}

/// Type that the engine used or recovered for a function, as C.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineType {
    pub name: String,
    pub definition: String,
    pub size: u64,
}

/// Type knowledge the engine declined, with its reason.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rejection {
    /// Directive text naming the declined knowledge, such as `Split::directive` returns.
    pub directive: String,

    /// Reason given by the engine.
    pub detail: String,
}

/// Instructions that contribute to one line of decompiler output.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LineMapping {
    /// One-based source line reported by the engine.
    pub line: usize,

    /// Addresses of the instructions contributing to this line.
    ///
    /// Several instructions can contribute to one line. These are not token mappings.
    pub addresses: Vec<u64>,
}

fn default_language() -> String {
    "c".into()
}

/// Language the decompiler prints a function in.
///
/// When no language is chosen, the engine follows the binary. It picks Rust for an image with
/// Rust code in it and C otherwise. C++ prints as C.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OutputLanguage {
    C,
    Rust,
    Go,
}

impl OutputLanguage {
    /// Every output language, in the order the language picker lists them.
    pub const ALL: [Self; 3] = [Self::C, Self::Rust, Self::Go];
    /// Returns the engine name of this language, also stored in projects and results.
    pub fn id(self) -> &'static str {
        match self {
            Self::C => "c",
            Self::Rust => "rust",
            Self::Go => "go",
        }
    }

    /// Returns the name shown to the user.
    pub fn label(self) -> &'static str {
        match self {
            Self::C => "C",
            Self::Rust => "Rust",
            Self::Go => "Go",
        }
    }

    /// Returns the language whose `id` is `id`.
    pub fn parse(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|language| language.id() == id)
    }
}

impl DecompilerOutput {
    //
    // MARK: Output queries
    //
    /// Returns `true` if `address` belongs to the decompiled function.
    ///
    /// Uses the body ranges reported by the engine, or the line mappings if there are none.
    pub fn contains_address(&self, address: u64) -> bool {
        if self.body.is_empty() {
            self.mappings
                .iter()
                .any(|mapping| mapping.addresses.contains(&address))
        } else {
            self.body.iter().any(|range| range.contains(&address))
        }
    }

    /// Returns the byte range of one-based `line` in `code`, without its line ending.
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

    /// Returns the sorted byte ranges of lines and comments mapped to `address`.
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

    /// Returns the byte ranges of lines and comments mapped to addresses in `selection`.
    ///
    /// Only engine mappings count. A selection in another image or address space
    /// matches nothing.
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

    /// Returns every instruction mapped to lines or comments that overlap a text selection.
    ///
    /// The result is not narrowed to a guessed exact match. An empty selection touches a
    /// line or comment when it sits inside it or at one of its edges.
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
