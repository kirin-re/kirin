//! Theme mapping for application-owned assembly tokens, shared by both program presentations.
use gpui_kit::{component::ActiveTheme, *};
use kirin_application::assembly::{Kind, Line};

pub(crate) fn highlights(line: &Line, cx: &App) -> Vec<(std::ops::Range<usize>, HighlightStyle)> {
    line.tokens
        .iter()
        .filter_map(|(range, kind)| {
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
                    let style = HighlightStyle {
                        color: Some(cx.theme().muted_foreground),
                        ..Default::default()
                    };
                    return Some((range.clone(), style));
                }
            };
            cx.theme().highlight_theme.style(name).map(|mut style| {
                // Keep row selection authoritative; syntax only styles the glyphs.
                style.background_color = None;
                (range.clone(), style)
            })
        })
        .collect()
}

pub fn render(line: Line, cx: &App) -> StyledText {
    let highlights = highlights(&line, cx);
    StyledText::new(line.text).with_highlights(highlights)
}
