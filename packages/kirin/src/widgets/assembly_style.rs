//! Maps assembly token kinds to theme colors for both linear and graph views.
use gpui_kit::{component::ActiveTheme, *};
use kirin_application::program_view::assembly::{Kind, Line};

pub(crate) fn highlights(line: &Line, cx: &App) -> Vec<(std::ops::Range<usize>, HighlightStyle)> {
    line.tokens
        .iter()
        .filter_map(|(range, kind)| Some((range.clone(), style(*kind, cx)?)))
        .collect()
}

/// How tokens of `kind` are drawn.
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
        Kind::Address => {
            return Some(HighlightStyle {
                color: Some(cx.theme().muted_foreground),
                ..Default::default()
            });
        }
    };
    cx.theme().highlight_theme.style(name).map(|mut style| {
        // Keep row selection authoritative; syntax only styles the glyphs.
        style.background_color = None;
        style
    })
}

pub fn render(line: Line, cx: &App) -> StyledText {
    let highlights = highlights(&line, cx);
    StyledText::new(line.text).with_highlights(highlights)
}
