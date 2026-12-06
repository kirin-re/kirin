//! Maps assembly token kinds to theme colors for both linear and graph views.

use gpui_kit::{component::ActiveTheme, *};
use kirin_app::program_view::assembly::{Kind, Line};

/// Returns the highlight ranges for the tokens of an assembly line.
pub(crate) fn highlights(line: &Line, cx: &App) -> Vec<(std::ops::Range<usize>, HighlightStyle)> {
    line.tokens
        .iter()
        .filter_map(|(range, kind)| Some((range.clone(), style(*kind, cx)?)))
        .collect()
}

/// Returns the highlight style for tokens of `kind`, if the theme defines one.
pub(crate) fn style(kind: Kind, cx: &App) -> Option<HighlightStyle> {
    let name = match kind {
        Kind::Mnemonic => "keyword",
        Kind::Register => "variable.special",
        Kind::Number => "number",
        Kind::String => "string",
        Kind::Symbol => "function",
        Kind::Punctuation => "punctuation",
        Kind::Keyword => "type",
        Kind::Comment => "comment",
        Kind::Address | Kind::Type | Kind::Index => {
            return Some(HighlightStyle {
                color: Some(cx.theme().muted_foreground),
                ..Default::default()
            });
        }
        Kind::Guide => {
            return Some(HighlightStyle {
                color: Some(cx.theme().border),
                ..Default::default()
            });
        }
    };
    cx.theme().highlight_theme.style(name).map(|mut style| {
        // Row selection owns the background. Syntax highlighting only colors the glyphs.
        style.background_color = None;
        style
    })
}

/// Renders an assembly line as styled text.
pub fn render(line: Line, cx: &App) -> StyledText {
    let highlights = highlights(&line, cx);
    StyledText::new(line.text).with_highlights(highlights)
}
