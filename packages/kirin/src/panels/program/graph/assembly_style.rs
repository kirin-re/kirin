//! Assembly token colors.
//!
//! Kirin draws the token kinds of assembly text in theme colors. The listing, the graph, hover
//! cards, the Context panel, and references tables all use the same colors.
//!
//! Each kind maps to a class (e.g. `kirin-asm-mnemonic`). The rules in `assembly.css` map
//! each class to a `--kirin-syntax-*` theme token, so a theme switch recolors the text without
//! rebuilding it.

use std::ops::Range;

use kirin_app::assembly::{Kind, Line};
use zgui::prelude::*;

/// Every kind in declaration order, so that `kind as usize` indexes this array.
pub const KINDS: [Kind; 12] = [
    Kind::Mnemonic,
    Kind::Register,
    Kind::Number,
    Kind::String,
    Kind::Symbol,
    Kind::Punctuation,
    Kind::Keyword,
    Kind::Comment,
    Kind::Address,
    Kind::Type,
    Kind::Index,
    Kind::Guide,
];

/// Returns the class with which tokens of `kind` are drawn.
pub fn class(kind: Kind) -> &'static str {
    match kind {
        Kind::Mnemonic => "kirin-asm-mnemonic",
        Kind::Register => "kirin-asm-register",
        Kind::Number => "kirin-asm-number",
        Kind::String => "kirin-asm-string",
        Kind::Symbol => "kirin-asm-symbol",
        Kind::Punctuation => "kirin-asm-punctuation",
        Kind::Keyword => "kirin-asm-keyword",
        Kind::Comment => "kirin-asm-comment",
        Kind::Address => "kirin-asm-address",
        Kind::Type => "kirin-asm-type",
        Kind::Index => "kirin-asm-index",
        Kind::Guide => "kirin-asm-guide",
    }
}

/// Stylesheet that gives each class its color. [`install`] adds it to a window.
pub const CSS: &str = include_str!("assembly.css");

/// Installs the token colors in the current window. Each component that draws assembly calls this.
pub fn install() {
    install_stylesheet("kirin-assembly", CSS);
}

/// Splits `text` into runs that are each within one token or in the gap between two tokens.
///
/// The runs cover all of `text`. `tokens` are byte ranges in order, as [`Line::tokens`] lists them.
pub fn runs(text: &str, tokens: &[(Range<usize>, Kind)]) -> Vec<(Range<usize>, Option<Kind>)> {
    let mut runs = Vec::with_capacity(tokens.len() * 2 + 1);
    let mut at = 0;
    for (range, kind) in tokens {
        let (start, end) = (
            range.start.max(at).min(text.len()),
            range.end.min(text.len()),
        );
        if start >= end {
            continue;
        }
        if at < start {
            runs.push((at..start, None));
        }
        runs.push((start..end, Some(*kind)));
        at = end;
    }
    if at < text.len() {
        runs.push((at..text.len(), None));
    }
    runs
}

/// Shows one line of assembly as inline text with each token in its color.
///
/// Use this for text that cannot be selected. The listing and graph rows use `SelectableText`
/// instead.
#[component]
pub fn AssemblyText(line: Line) -> impl IntoView {
    install();
    let parts: Vec<_> = runs(&line.text, &line.tokens)
        .into_iter()
        .map(|(range, kind)| {
            let text = line.text[range].to_owned();
            let class = kind.map_or("", self::class);
            view! { text(class = class) {{text}} }
        })
        .collect();
    view! { box(class = "kirin-asm") {{parts}} }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_cover_the_text_once() {
        let tokens = vec![
            (0..3, Kind::Mnemonic),
            (5..8, Kind::Register),
            (20..40, Kind::Comment),
        ];
        let text = "mov  eax, [rbx+0x8]  ; note";
        let runs = runs(text, &tokens);
        assert_eq!(runs[0], (0..3, Some(Kind::Mnemonic)));
        assert_eq!(runs[1], (3..5, None));
        assert_eq!(runs[2], (5..8, Some(Kind::Register)));
        assert_eq!(runs[3], (8..20, None));
        assert_eq!(runs[4], (20..text.len(), Some(Kind::Comment)));
        assert_eq!(runs.len(), 5);
        assert!(super::runs("", &tokens).is_empty());
    }

    #[test]
    fn every_kind_has_its_own_class() {
        let mut classes: Vec<_> = KINDS.iter().map(|k| class(*k)).collect();
        classes.sort_unstable();
        classes.dedup();
        assert_eq!(classes.len(), KINDS.len());
        assert!(KINDS.iter().enumerate().all(|(i, k)| *k as usize == i));
    }
}
