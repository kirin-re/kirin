//! Resolved identifiers stay a single visual token, including qualified labels.
use super::*;
use kirin_domain::{program::Program, pseudocode::identifiers::Target};
use std::{collections::BTreeSet, ops::Range};

pub(super) struct Span {
    range: Range<usize>,
    token: &'static str,
}

// Build once per result, not on every frame or caret movement.
pub(super) fn spans(result: &Pseudocode, program: Option<&Program>) -> Vec<Span> {
    let functions: BTreeSet<_> = program
        .into_iter()
        .flat_map(|program| program.functions.iter().map(|function| function.start))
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
            Some(Span {
                range: reference.range.clone(),
                token: if functions.contains(&address) {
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

pub(super) fn decorations(
    spans: &[Span],
    edit: Option<&editing::EditState>,
    cx: &App,
) -> Vec<TextDecoration> {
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
            let mut style = cx
                .theme()
                .highlight_theme
                .style(span.token)
                .unwrap_or_default();
            style.color = Some(style.color.unwrap_or(cx.theme().foreground));
            style.font_style = Some(style.font_style.unwrap_or(FontStyle::Normal));
            style.font_weight = Some(style.font_weight.unwrap_or(FontWeight::NORMAL));
            style.background_color = None;
            Some(TextDecoration::new(range, style))
        })
        .collect()
}
