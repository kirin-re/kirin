//! Colours for identifiers by what they refer to.
//!
//! The decompiler colours identifiers by what they refer to on top of the syntax highlighting.
//!
//! Functions, variables, labels, and imports each get their own editor text style. A qualified
//! label is coloured as one token.

use std::collections::HashSet;
use std::ops::Range;

use kirin_core::decompiler::DecompilerOutput;
use kirin_core::decompiler::identifiers::Target;
use kirin_core::program::Program;
use smallvec::SmallVec;
use zgui::canvas::zgui_color::Color;
use zgui_editor::{Paint, StyleSpans, TextStyle};

use crate::panels::decompiler::editing::EditState;

/// Range of the shown text that is drawn in the style of one semantic token.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Span {
    pub range: Range<usize>,
    pub token: &'static str,
}

/// Token name for imports. Imports use the import colour of the Inventory instead of a syntax
/// colour.
const IMPORT: &str = "import";

/// Semantic token names. They are the first entries of the style table.
const TOKENS: [&str; 4] = ["function", "variable", "label", IMPORT];

/// Style table entry for the link under the pointer. It follows the semantic tokens.
const LINK: u16 = TOKENS.len() as u16;

/// Custom properties from which the colours of the style table come, in table order.
pub(crate) const COLORS: [&str; 5] = [
    "kirin-decompiler-function",
    "kirin-decompiler-variable",
    "kirin-decompiler-label",
    "kirin-decompiler-import",
    "kirin-decompiler-link",
];

/// Returns the text style table for a decompiler editor.
///
/// `colors` contains one entry per [`COLORS`] item, as the theme resolves them.
///
/// The colours are passed as literal values. zgui-editor 4dc5748 shows a colour given as a custom
/// property only after the next resize, while a literal colour is shown at once.
pub(crate) fn table(colors: &[Option<Color>]) -> Vec<TextStyle> {
    let paint = |index: usize| -> Option<Paint> {
        Some(match colors.get(index).copied().flatten() {
            Some(color) => Paint::Color(color),
            None => COLORS[index].into(),
        })
    };
    let mut table: Vec<TextStyle> = (0..TOKENS.len())
        .map(|index| TextStyle {
            color: paint(index),
            ..TextStyle::default()
        })
        .collect();
    table.push(TextStyle {
        color: paint(LINK as usize),
        underline: true,
        ..TextStyle::default()
    });
    table
}

/// Returns the styled spans of the identifiers in `result`. `program` is used to tell them apart.
///
/// Declarations of the function and its locals get their own tokens. A
/// reference to an import gets the import token. Any other reference is a function if it starts a
/// function, a label if it is inside one, and a variable otherwise. Without a `program`, every
/// reference is a variable.
///
/// This runs on the decompile worker before the result is published to the editor.
pub(crate) fn spans(result: &DecompilerOutput, program: Option<&Program>) -> Vec<Span> {
    let imports: HashSet<_> = program
        .into_iter()
        .flat_map(|program| {
            program.linkage.imports.iter().flat_map(|import| {
                [import.slot, import.stub, import.address]
                    .into_iter()
                    .flatten()
            })
        })
        .collect();
    let import_names: HashSet<_> = program
        .into_iter()
        .flat_map(|program| {
            program
                .linkage
                .imports
                .iter()
                .map(|import| import.name.as_str())
        })
        .collect();
    let mut spans = Vec::new();
    if let Some(range) = &result.identifiers.declaration {
        spans.push(Span {
            range: range.clone(),
            token: "function",
        });
    }
    if let Some(locals) = &result.identifiers.locals {
        spans.extend(locals.iter().map(|field| Span {
            range: field.range.clone(),
            token: "variable",
        }));
    }
    if let Some(references) = &result.identifiers.references {
        spans.extend(references.iter().filter_map(|reference| {
            let Target::Address(address) = reference.target else {
                return None;
            };
            let import = imports.contains(&address)
                || program.is_some_and(|program| {
                    program
                        .functions
                        .binary_search_by_key(&address, |function| function.start)
                        .ok()
                        .is_some_and(|index| {
                            import_names.contains(program.functions[index].name.as_str())
                        })
                });
            Some(Span {
                range: reference.range.clone(),
                // Calls and uses of imports are drawn in the import colour of the Inventory.
                token: if import {
                    IMPORT
                } else if program
                    .is_some_and(|program| program.functions.starting_at(address).is_some())
                {
                    "function"
                } else if program.is_some_and(|program| program.function_at(address).is_some()) {
                    // A code address inside a function is a goto label.
                    "label"
                } else {
                    "variable"
                },
            })
        }));
    }
    spans
}

/// Returns the range and style index of each span in the shown text.
///
/// While a draft is open, the spans are shifted to match its text so that an edited name keeps its
/// colour. The hovered link replaces the spans that it covers.
pub(crate) fn styled(
    spans: &[Span],
    edit: Option<&EditState>,
    hovered: Option<Range<usize>>,
) -> Vec<(Range<usize>, u16)> {
    let mut styled: Vec<(Range<usize>, u16)> = spans
        .iter()
        .filter_map(|span| {
            let range = match edit {
                Some(edit) => {
                    let draft = edit.draft.range();
                    let original = draft.start..draft.start + edit.draft.original_value().len();
                    if !edit.is_comment() && span.range == original {
                        draft
                    } else {
                        edit.draft.unchanged_range(span.range.clone())?
                    }
                }
                None => span.range.clone(),
            };
            let index = TOKENS
                .iter()
                .position(|token| *token == span.token)
                .expect("a semantic style token") as u16;
            Some((range, index))
        })
        .collect();
    if let Some(range) = hovered {
        styled.retain(|(other, _)| other.end <= range.start || other.start >= range.end);
        styled.push((range, LINK));
    }
    styled.sort_by_key(|(range, _)| range.start);
    styled
}

/// Returns the spans of `styled` split by line in the form that the editor takes.
///
/// There is one entry per line of `text`, starting from line 0. The offsets of each span are
/// relative to the start of its line.
pub(crate) fn lines(text: &ropey::Rope, styled: &[(Range<usize>, u16)]) -> Vec<StyleSpans> {
    let length = text.len_bytes();
    let mut lines: Vec<StyleSpans> = vec![SmallVec::new(); text.len_lines()];
    for (range, style) in styled {
        if range.start >= range.end || range.end > length {
            continue;
        }
        let mut start = range.start;
        while start < range.end {
            let line = text.byte_to_line(start);
            let line_start = text.line_to_byte(line);
            let line_end = text.line_to_byte(line + 1).min(range.end);
            let end = line_end.max(start + 1).min(range.end);
            if let Some(spans) = lines.get_mut(line) {
                spans.push((
                    (start - line_start) as u32,
                    (end - line_start) as u32,
                    *style,
                ));
            }
            start = end;
        }
    }
    for spans in &mut lines {
        spans.sort_by_key(|span| span.0);
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reference_styles_preserve_import_precedence_and_interior_labels() {
        use kirin_core::{
            decompiler::identifiers::{LocalField, Reference},
            linkage::Import,
        };
        let mut program = kirin_core::program::sample();
        let stub = program.functions[0].start;
        let function = program.functions[1].start;
        program.linkage.imports.push(Import {
            name: program.functions[0].name.clone(),
            library: None,
            kind: Default::default(),
            slot: Some(0x9000),
            stub: Some(0x9100),
            address: Some(0x9200),
            demangled: None,
        });
        let mut output: DecompilerOutput = serde_json::from_value(serde_json::json!({
            "function": program.location(function), "revision": 0, "name": "test",
            "code": "abcdefghij", "mappings": [], "warnings": []
        }))
        .unwrap();
        output.identifiers.references = Some(
            [stub, 0x9000, 0x9100, 0x9200, function, function + 1, 0xffff]
                .into_iter()
                .enumerate()
                .map(|(index, address)| Reference {
                    range: index..index + 1,
                    target: Target::Address(address),
                })
                .collect(),
        );
        output
            .identifiers
            .references
            .as_mut()
            .unwrap()
            .push(Reference {
                range: 7..8,
                target: Target::Declaration(8..9),
            });
        output.identifiers.declaration = Some(8..9);
        output.identifiers.locals = Some(vec![LocalField {
            declaration: None,
            range: 9..10,
            variable: 0,
            selector: "x".into(),
        }]);
        let styled = spans(&output, Some(&program));
        assert_eq!(
            styled.iter().map(|span| span.token).collect::<Vec<_>>(),
            [
                "function", "variable", IMPORT, IMPORT, IMPORT, IMPORT, "function", "label",
                "variable"
            ]
        );
        assert_eq!(styled[2].range, 0..1);
        assert_eq!(styled.last().unwrap().range, 6..7);
        assert!(
            spans(&output, None)[2..]
                .iter()
                .all(|span| span.token == "variable")
        );
    }

    #[test]
    fn the_table_uses_resolved_colours_and_names_the_rest() {
        let red = Color::srgb(1.0, 0.0, 0.0, 1.0);
        let table = table(&[Some(red)]);
        assert_eq!(table.len(), COLORS.len());
        assert_eq!(table[0].color, Some(Paint::Color(red)));
        assert_eq!(table[3].color, Some(Paint::from("kirin-decompiler-import")));
        assert!(table[LINK as usize].underline);
    }

    #[test]
    fn the_hovered_link_replaces_the_styles_under_it() {
        let spans = [
            Span {
                range: 0..3,
                token: "function",
            },
            Span {
                range: 5..8,
                token: "variable",
            },
        ];
        assert_eq!(styled(&spans, None, Some(5..8)), [(0..3, 0), (5..8, LINK)]);
    }

    #[test]
    fn styles_split_at_line_ends_in_line_local_bytes() {
        let text = ropey::Rope::from_str("int a;\nlong bé;\n");
        let lines = lines(&text, &[(4..5, 1), (12..15, 0), (5..9, 2)]);
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0].as_slice(), [(4, 5, 1), (5, 7, 2)]);
        assert_eq!(lines[1].as_slice(), [(0, 2, 2), (5, 8, 0)]);
        assert!(lines[2].is_empty());
    }
}
