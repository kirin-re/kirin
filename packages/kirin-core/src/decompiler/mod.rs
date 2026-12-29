//! Decompiled text of one function and its mappings to the program.
//!
//! [`DecompilerOutput`] pairs the decompiled source text with engine mappings from text spans to
//! instructions, variables, and types. Offsets into the text are UTF-8 byte offsets.
//!
//! The [`identifiers`] submodule stores the spans of names that Kirin resolves in the text.

pub mod identifiers;

use crate::Location;
use serde::{Deserialize, Serialize};
use std::ops::Range;

//
// MARK: Decompiler output
//

/// Result of decompiling one function.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DecompilerOutput {
    /// Entry point of the decompiled function.
    pub function: Location,

    /// Program revision the function was decompiled from.
    pub revision: u64,
    /// Name the engine prints for the function.
    pub name: String,
    /// Decompiled source text. The byte ranges of tokens and comments are offsets into this text.
    pub code: String,

    /// Output language ID matching [`OutputLanguage::id`].
    #[serde(default = "default_language")]
    pub language: String,
    /// Lines of `code` with the addresses of the instructions that each line was decompiled from.
    pub mappings: Vec<LineMapping>,

    /// Address ranges of the function body that the engine reported.
    ///
    /// A body can have several ranges. Code between them is not part of the body.
    #[serde(default)]
    pub body: Vec<Range<u64>>,
    /// Variables reported by the engine, including locals and parameters.
    #[serde(default)]
    pub variables: Vec<Variable>,
    /// Project comments printed in `code`.
    #[serde(default)]
    pub comments: Vec<CommentSpan>,
    /// Warnings that the engine reported while decompiling.
    pub warnings: Vec<String>,

    /// C declarations of the composite, enum, and alias types that the function uses.
    ///
    /// The list also contains the record types that the engine recovered, which are named
    /// `struct_N`.
    #[serde(default)]
    pub types: Vec<EngineType>,

    /// Knowledge that the engine declined to apply when it produced this output.
    ///
    /// The list is filled only by a live decompile and is not serialized.
    #[serde(skip)]
    pub rejected: Vec<Rejection>,

    /// Tokens of `code` in text order.
    ///
    /// The list is empty if the engine did not produce an exact token map. The text is then the
    /// only source of information.
    #[serde(default)]
    pub tokens: Vec<Token>,

    /// Identifier spans that Kirin resolved in `code`. They are not serialized.
    #[serde(skip)]
    pub identifiers: identifiers::Identifiers,
}

impl DecompilerOutput {
    /// Updates token spans for replacing `range` of `code` with `len` bytes.
    ///
    /// - A token that contains `range` is kept and resized to cover the replacement.
    /// - Tokens after `range` move by the change in length.
    /// - Tokens that overlap `range` without containing it are removed.
    ///
    /// Pass `range` as it was before the text is replaced.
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
/// Span of [`DecompilerOutput::code`] that the engine printed for one program element.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Token {
    /// Byte span of the token in `code`.
    pub range: Range<usize>,
    /// Semantic category of the token.
    pub kind: TokenKind,

    /// Address of the instruction the token stands for.
    #[serde(default)]
    pub address: Option<u64>,

    /// Entry address of the called function, set on the function-name token.
    #[serde(default)]
    pub callee: Option<u64>,

    /// Index into [`DecompilerOutput::variables`].
    #[serde(default)]
    pub variable: Option<usize>,
    /// Kind of declaration that the token is part of. It is `None` outside a declaration.
    #[serde(default)]
    pub declaration: Option<Declaration>,

    /// Type name for a type token, or owning type name for a field token.
    #[serde(default)]
    pub ty: Option<String>,

    /// Position of the field within its owner type.
    ///
    /// This is the byte offset for a structure field, or the member index for a union.
    #[serde(default)]
    pub field: Option<i64>,

    /// Address of the global data object represented by this variable token.
    #[serde(default)]
    pub global: Option<u64>,

    /// Split that moves the value of this variable token into a variable of its own.
    ///
    /// It is set only when the engine merged values into this variable that could be kept apart.
    #[serde(default)]
    pub split: Option<Split>,

    /// Union access edge for a union field token, where the user can force a different field.
    #[serde(default)]
    pub union_edge: Option<UnionEdge>,

    /// Integer constant that the engine printed as this token.
    #[serde(default)]
    pub constant: Option<Constant>,

    /// Call expression that this token is part of. It is set on every token of the call.
    #[serde(default)]
    pub call: Option<CallSite>,
}

/// Call made by the decompiled code.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallSite {
    /// Address of the call instruction.
    pub address: u64,

    /// C prototype that the decompiler applies to the call.
    ///
    /// It is the callee's prototype, an override, or a prototype built from the arguments and
    /// result of the call.
    pub prototype: String,
}

/// Integer constant printed in decompiler output.
///
/// A Display As choice is keyed by the address, value, and size of the constant.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Constant {
    /// Address of the instruction that reads the constant.
    pub address: u64,
    /// Value the instruction reads.
    pub value: u64,

    /// Size in bytes.
    pub size: u32,
}

impl Constant {
    /// Returns `true` if `language` has a valid character literal for this constant.
    ///
    /// The engine prints character literals for printable ASCII, NUL, tab, line feed, and carriage
    /// return. In Rust, only single-byte constants qualify, because a byte literal such as `b'A'`
    /// is a `u8`.
    pub fn has_character(&self, language: OutputLanguage) -> bool {
        let ascii = (0x20..0x7f).contains(&self.value) || matches!(self.value, 0 | 9 | 10 | 13);
        ascii && (language != OutputLanguage::Rust || self.size == 1)
    }
}

/// Display format the user chose for a constant (Binary Ninja's "Display As").
///
/// The format is a number base, a character literal, or an enumeration whose member names make up
/// the value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DisplayAs {
    /// Prints the value in hexadecimal.
    Hex,
    /// Prints the value in decimal.
    Decimal,
    /// Prints the value in octal.
    Octal,
    /// Prints the value in binary.
    Binary,
    /// Prints the value as a character literal.
    Character,
    /// Prints the names of the enumeration members that make up the value.
    Enumeration(crate::types::TypeId),
}

impl DisplayAs {
    /// Returns the [`Display`] that the engine prints `constant` with.
    ///
    /// # Returns
    ///
    /// Returns `None` for an enumeration that no longer exists in `types` or that has no members
    /// for the value.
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

/// Constant display format sent to the engine.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Display {
    /// Prints the value in hexadecimal.
    Hex,
    /// Prints the value in decimal.
    Decimal,
    /// Prints the value in octal.
    Octal,
    /// Prints the value in binary.
    Binary,
    /// Prints the value as a character literal.
    Character,

    /// Enumeration member names in a form such as `A`, `A|B`, or `~A`.
    ///
    /// See [`crate::types::TypeTable::enum_names`].
    Names(String),
}

/// Value of a merged variable that becomes a variable of its own.
///
/// This is Ghidra's "Split Out As New Variable". Every token of a value that must stay
/// together is given the same split.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Split {
    /// Address of the instruction the hash is anchored at.
    pub address: u64,

    /// Engine data-flow hash of the value.
    pub hash: u64,

    /// Size of the value in bytes.
    pub size: u32,
}

/// Place where code reads a union through one field, which the user can replace with another field.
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

    /// Field names of the union in declaration order.
    pub fields: Vec<String>,
}

impl UnionEdge {
    /// Returns the forced field for this edge, where `field` is an index into `fields`.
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
    /// Address of the instruction that reads the union.
    pub address: u64,
    /// Data-flow hash of the edge. It is the same value as [`UnionEdge::hash`].
    pub hash: u64,

    /// Name of the union type.
    pub union: String,

    /// Index into the field names of the union.
    pub field: u32,
}

impl UnionField {
    /// Returns `true` if this field is forced at `edge`.
    pub fn at(&self, edge: &UnionEdge) -> bool {
        self.address == edge.address && self.hash == edge.hash
    }
}

/// Semantic category of a decompiler token.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TokenKind {
    /// Punctuation and keywords.
    Syntax,
    /// Name of a local or global variable.
    Variable,
    /// Operator.
    Op,
    /// Name of a function.
    #[serde(rename = "funcname")]
    Function,
    /// Name of a type.
    Type,
    /// Name of a field.
    Field,
    /// Comment text.
    Comment,
    /// Label.
    Label,
    /// Constant value.
    Value,
}

/// Kind of declaration a token belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Declaration {
    /// Local variable.
    Local,
    /// Parameter.
    Param,
    /// Return value.
    Return,
    /// Function.
    Function,
}

/// Body of a project comment as printed in the decompiled code.
///
/// The comment delimiters are not part of the body. The address comes from the applied annotation,
/// not from matching the text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommentSpan {
    /// Address that the comment is attached to.
    pub address: u64,
    /// Byte span of the comment body in `code`.
    pub range: Range<usize>,
    /// Place that the comment is attached to.
    #[serde(default)]
    pub kind: CommentKind,
}

/// Place a project comment is attached to in decompiler output.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CommentKind {
    /// Statement in the function body.
    #[default]
    Statement,
    /// The function as a whole.
    Function,

    /// The declaration of the local with this selector.
    Local {
        /// Selector of the local.
        selector: String,
    },
}

/// Variable that the engine reports for one decompiler result.
///
/// The printed name is only a selector within that result. The same variable can be given
/// another name after reanalysis.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Variable {
    /// Name that the engine prints for the variable.
    pub name: String,
    /// Engine kind of the variable.
    pub kind: String,
    /// Argument position of a parameter. It is `None` for other variables.
    pub arg_index: Option<u64>,
    /// Offset of the variable on the stack. It is `None` for a variable that is not on the stack.
    pub stack_offset: Option<i64>,
    /// Size of the variable in bytes.
    pub size: u64,
    /// One-based line numbers in `code` where the variable appears.
    pub line_numbers: Vec<usize>,
    /// Instruction addresses that use the variable.
    pub addresses: Vec<u64>,

    /// Engine type of the variable in C syntax (e.g. `struct_2 *`).
    #[serde(default, rename = "type")]
    pub ty: Option<String>,
}

//
// MARK: Annotations
//
/// User knowledge requested for a single decompiled function.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Annotation {
    /// Renames the local identified by `selector`.
    RenameLocal {
        /// Engine selector of the local. User renames do not change it.
        selector: String,
        /// New name for the local.
        name: String,
    },
    /// Attaches a comment to the instruction at `address`.
    Comment {
        /// Address of the instruction.
        address: u64,
        /// Comment text.
        text: String,
    },

    /// Type of a local. The local is selected by its name in the printed output.
    ///
    /// Advisory retypes come from debug info. If an earlier retype merges away the target local,
    /// Kirin drops the advisory retype silently.
    Retype {
        /// Name of the local in the printed output.
        selector: String,
        /// C declaration of the local's new type.
        declaration: String,
        /// If true, the retype comes from debug info and is advisory.
        advisory: bool,
    },

    /// Signature of the decompiled function itself.
    Prototype {
        /// C declaration of the signature.
        declaration: String,
    },

    /// Signature of another function that the decompiled function calls.
    PrototypeAt {
        /// Address of the called function.
        address: u64,
        /// C declaration of the signature.
        declaration: String,
    },

    /// Type of a global, declared as `T name` with the name of the global.
    GlobalType {
        /// Address of the global.
        address: u64,
        /// C declaration of the global in the form `T name`.
        declaration: String,
    },

    /// Name of a global without declaring its type or extent.
    GlobalName {
        /// Address of the global.
        address: u64,
        /// C identifier for the global.
        name: String,
    },

    /// Value split out of a merged variable.
    Split(Split),

    /// Union field forced at a union access edge.
    UnionField(UnionField),

    /// Display format of an integer constant.
    DisplayAs {
        /// Constant that the format applies to.
        constant: Constant,
        /// Format to print the constant with.
        display: Display,
    },

    /// Prototype applied to a single call (Binary Ninja's "Override Call Type").
    CallSignature {
        /// Address of the call instruction.
        address: u64,
        /// C declaration of the call's prototype.
        declaration: String,
    },
}

impl Annotation {
    /// Returns `true` if the engine may decline this annotation without making the result wrong.
    ///
    /// A declined soft annotation is recorded as a rejection. The function is decompiled without
    /// it.
    pub fn soft(&self) -> bool {
        !matches!(self, Self::RenameLocal { .. } | Self::Comment { .. })
    }
}

/// C definition of a type that the engine used or recovered for a function.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineType {
    /// Name of the type.
    pub name: String,
    /// C definition of the type.
    pub definition: String,
    /// Size of the type in bytes.
    pub size: u64,
}

/// Record of knowledge that the engine declined to apply.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rejection {
    /// Knowledge that the engine declined.
    pub subject: Declined,

    /// Reason given by the engine.
    pub detail: String,
}

/// Knowledge that the engine declined.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Declined {
    /// Annotation that was sent with the decompile request.
    Annotation(Annotation),

    /// Name of a type that the engine refused when it loaded the program.
    Type(String),
}

/// Instructions that contribute to one line of decompiler output.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LineMapping {
    /// One-based source line reported by the engine.
    pub line: usize,

    /// Addresses of the instructions that contribute to this line.
    ///
    /// Several instructions can contribute to one line. The mapping is per line, not per token.
    pub addresses: Vec<u64>,
}

fn default_language() -> String {
    "c".into()
}

/// Language the decompiler prints a function in.
///
/// When no language is chosen, the engine picks one from the binary. It picks Rust for an image
/// that contains Rust code and C for any other image. C++ is printed as C.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OutputLanguage {
    /// C source.
    C,
    /// Rust source.
    Rust,
    /// Go source.
    Go,
}

impl OutputLanguage {
    /// Every output language in the order of the language picker.
    pub const ALL: [Self; 3] = [Self::C, Self::Rust, Self::Go];
    /// Returns the engine name of this language. Projects and results store this name.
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

    /// Returns the language with ID `id`, or `None` if `id` is not recognized.
    pub fn parse(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|language| language.id() == id)
    }
}

impl DecompilerOutput {
    //
    // MARK: Output queries
    //
    /// Returns `true` if the engine declined `annotation` in this decompile.
    pub fn declined(&self, annotation: &Annotation) -> bool {
        self.declined_reason(annotation).is_some()
    }

    /// Returns the engine's rejection message for `annotation`, if it was declined.
    pub fn declined_reason(&self, annotation: &Annotation) -> Option<&str> {
        self.rejected.iter().find_map(|r| {
            matches!(&r.subject, Declined::Annotation(a) if a == annotation)
                .then(|| r.detail.lines().next().unwrap_or(r.detail.as_str()))
        })
    }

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

    /// Returns the byte range of one-based `line` in `code`. The range does not include the line
    /// ending.
    ///
    /// Returns `None` if `code` has fewer lines.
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
    /// Line matches come from the engine mappings, and comment matches come from the applied
    /// comments. Returns no ranges for a selection in another image or address space.
    pub fn ranges_for_selection(&self, selection: &crate::Selection) -> Vec<Range<usize>> {
        let location = selection.location();

        if location.program != self.function.program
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
    /// The result is not narrowed to a guessed exact match. An empty selection matches any line or
    /// comment whose closed range (`start..=end`) contains the cursor position.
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
            "function": {"program": "i", "address_space": "ram", "virtual_address": 0},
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

        // A range across two tokens removes both.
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
                program: "test".into(),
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
            program: "other".into(),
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
