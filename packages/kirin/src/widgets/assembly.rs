//! Colored instruction text.
//!
//! This widget shows an instruction in the same colors as the listing.

use kirin_app::assembly::{Kind, Line};
use zgui::prelude::*;

/// Returns the CSS class that colors a token of `kind`.
fn token_class(kind: Option<Kind>) -> &'static str {
    match kind {
        Some(Kind::Mnemonic) => "kirin-syntax-keyword",
        Some(Kind::Register) => "kirin-syntax-register",
        Some(Kind::Number) => "kirin-syntax-number",
        Some(Kind::String) => "kirin-syntax-string",
        Some(Kind::Symbol) => "kirin-syntax-function",
        Some(Kind::Punctuation) => "kirin-syntax-punctuation",
        Some(Kind::Keyword) => "kirin-syntax-type",
        Some(Kind::Comment) => "kirin-syntax-comment",
        Some(Kind::Address | Kind::Type | Kind::Index) => "kirin-muted",
        Some(Kind::Guide) => "kirin-guide-text",
        None => "",
    }
}

/// Splits `line` into runs. Each token becomes a run tagged with its kind. Plain text between
/// tokens becomes runs without a kind.
fn runs(line: &Line) -> Vec<(String, Option<Kind>)> {
    let mut runs = Vec::new();
    let mut at = 0;
    for (range, kind) in &line.tokens {
        if range.start < at || range.end > line.text.len() {
            continue;
        }
        if range.start > at {
            runs.push((line.text[at..range.start].to_owned(), None));
        }
        runs.push((line.text[range.clone()].to_owned(), Some(*kind)));
        at = range.end;
    }
    if at < line.text.len() {
        runs.push((line.text[at..].to_owned(), None));
    }
    runs
}

/// Shows `line` as inline runs in one box. Because there is a single box, an ellipsis can cut the
/// whole line.
#[component]
pub fn Assembly(line: Line, #[prop(into, optional)] class: Classes) -> impl IntoView {
    let parts: Vec<AnyView> = runs(&line)
        .into_iter()
        .map(|(run, kind)| AnyView::new(view! { text(class = token_class(kind)) {{run}} }))
        .collect();
    view! { box(class = "kirin-mono", class = class) {{parts}} }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_cover_the_line_in_order() {
        let line = kirin_app::assembly::instruction("x86-64", "mov", "rax, 0x10", false);
        let text: String = runs(&line).into_iter().map(|(run, _)| run).collect();
        assert_eq!(text, line.text);
        assert_eq!(runs(&line)[0], ("mov".to_owned(), Some(Kind::Mnemonic)));
    }
}
