//! Colors resolved identifiers in decompiler output by what they name.
//!
//! Each identifier, including a qualified name, is styled as a single token.

use super::*;
use kirin_core::{decompiler::identifiers::Target, program::Program};
use std::{collections::HashSet, ops::Range};

pub(super) struct Span {
    range: Range<usize>,
    token: &'static str,
}

/// Computes the style spans for the identifiers in `result`.
///
/// Runs on the result worker before the output is published to the editor.
pub(super) fn spans(result: &DecompilerOutput, program: Option<&Program>) -> Vec<Span> {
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
                // Calls and uses of imports take the Inventory's import colour.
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

/// Token name for imports.
///
/// It is not a syntax-theme token. Imports use the `magenta` color of the theme palette,
/// matching the import icon in the Inventory.
const IMPORT: &str = "import";

const TOKENS: [&str; 4] = ["function", "variable", "label", IMPORT];

/// Style inputs last installed in the editor, so decorations are rebuilt only on change.
#[derive(Default)]
pub(super) struct Cache {
    key: Option<StyleKey>,
}
#[derive(PartialEq)]
struct StyleKey {
    styles: [HighlightStyle; 4],

    /// Draft range, original length of the drafted text, and whether the draft is a comment.
    edit: Option<(Range<usize>, usize, bool)>,
}
impl Cache {
    /// Drops the cached decorations.
    pub fn invalidate(&mut self) {
        self.key = None;
    }

    /// Returns the decorations for `spans` if the theme or the draft changed since the last
    /// call.
    ///
    /// While a draft is open, the span of the drafted identifier follows the draft.
    /// Other spans keep their place, and spans that the draft changed are dropped.
    pub fn update(
        &mut self,
        spans: &[Span],
        edit: Option<&editing::EditState>,
        cx: &App,
    ) -> Option<Vec<TextDecoration>> {
        let styles = TOKENS.map(|token| {
            let mut style = cx.theme().highlight_theme.style(token).unwrap_or_default();
            style.color = Some(if token == IMPORT {
                cx.theme().magenta
            } else {
                style.color.unwrap_or(cx.theme().foreground)
            });
            style.font_style = Some(style.font_style.unwrap_or(FontStyle::Normal));
            style.font_weight = Some(style.font_weight.unwrap_or(FontWeight::NORMAL));
            style.background_color = None;
            style
        });
        let key = StyleKey {
            styles,
            edit: edit.map(|edit| {
                (
                    edit.draft.range(),
                    edit.draft.original_value().len(),
                    edit.is_comment(),
                )
            }),
        };

        if !self.replace(key) {
            return None;
        }
        Some(
            spans
                .iter()
                .filter_map(|span| {
                    let range = if let Some(edit) = edit {
                        let original = edit.draft.range().start
                            ..edit.draft.range().start + edit.draft.original_value().len();
                        if !edit.is_comment() && span.range == original {
                            edit.draft.range()
                        } else {
                            edit.draft.unchanged_range(span.range.clone())?
                        }
                    } else {
                        span.range.clone()
                    };
                    let index = TOKENS
                        .iter()
                        .position(|token| *token == span.token)
                        .expect("semantic style token");
                    Some(TextDecoration::new(range, styles[index]))
                })
                .collect(),
        )
    }

    fn replace(&mut self, key: StyleKey) -> bool {
        if self.key.as_ref() == Some(&key) {
            return false;
        }
        self.key = Some(key);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[core::prelude::v1::test]
    fn semantic_cache_reinstalls_on_theme_draft_and_document_changes() {
        let mut cache = Cache::default();
        let key = || StyleKey {
            styles: [HighlightStyle::default(); 4],
            edit: None,
        };
        assert!(cache.replace(key()));
        assert!(!cache.replace(key()));
        let mut themed = key();
        themed.styles[0].font_weight = Some(FontWeight::BOLD);
        assert!(cache.replace(themed));
        let draft = || StyleKey {
            styles: [HighlightStyle::default(); 4],
            edit: Some((2..8, 4, false)),
        };
        assert!(cache.replace(draft()));
        assert!(!cache.replace(draft()));
        let mut resized = draft();
        resized.edit.as_mut().unwrap().0.end = 9;
        assert!(cache.replace(resized));
        let mut comment = draft();
        comment.edit.as_mut().unwrap().2 = true;
        assert!(cache.replace(comment));
        assert!(cache.replace(key()));
        cache.invalidate();
        assert!(cache.replace(key()));
    }

    #[core::prelude::v1::test]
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
}
