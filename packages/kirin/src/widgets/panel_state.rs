//! Provides shared loading, empty and notice states so that every panel waits and fails alike.
//!
//! - [`loading`] and [`empty`] replace a panel's content while it has nothing to show.
//! - [`notice`] is a slim strip above content that is still shown, such as stale or
//!   refreshing text.

use gpui_kit::{
    component::{
        ActiveTheme, Icon, Sizable,
        empty::{Empty, EmptyDescription, EmptyHeader, EmptyMedia, EmptyMediaVariant, EmptyTitle},
        spinner::Spinner,
    },
    *,
};

/// Tone of a panel state: neutral information or something that went wrong.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Neutral,
    Warning,
}

fn frame(media: AnyElement, title: SharedString, detail: Option<SharedString>) -> Empty {
    let mut header = EmptyHeader::new()
        .media(
            EmptyMedia::new()
                .with_variant(EmptyMediaVariant::Icon)
                .child(media),
        )
        .title(EmptyTitle::new().text_sm().child(title));
    if let Some(detail) = detail {
        header = header.description(EmptyDescription::new().text_sm().child(detail));
    }

    // Panels can be narrow, so use less than the default padding to leave room for content.
    Empty::new().size_full().p_4().border_0().header(header)
}

/// Returns a loading state for work in progress that has nothing to show yet.
pub fn loading(title: impl Into<SharedString>, detail: Option<SharedString>) -> Empty {
    frame(
        Spinner::new().small().into_any_element(),
        title.into(),
        detail,
    )
}

/// Returns an empty state for a panel with nothing to show.
///
/// Takes [`Tone::Warning`] when the panel is empty because something failed.
pub fn empty(
    icon: impl Into<Icon>,
    tone: Tone,
    title: impl Into<SharedString>,
    detail: Option<SharedString>,
    cx: &App,
) -> Empty {
    let color = match tone {
        Tone::Neutral => cx.theme().muted_foreground,
        Tone::Warning => cx.theme().warning,
    };
    frame(
        icon.into().small().text_color(color).into_any_element(),
        title.into(),
        detail,
    )
}

/// Returns a compact strip shown above content that stays visible.
///
/// If `busy` is true, the strip shows a spinner for content that is refreshing. Otherwise it
/// states a caveat about the content.
pub fn notice(text: impl Into<SharedString>, tone: Tone, busy: bool, cx: &App) -> Div {
    let tone = match (busy, tone) {
        (true, _) => crate::widgets::alerts::Tone::Progress,
        (false, Tone::Neutral) => crate::widgets::alerts::Tone::Info,
        (false, Tone::Warning) => crate::widgets::alerts::Tone::Warning,
    };
    crate::widgets::alerts::strip(
        tone,
        None,
        text,
        crate::widgets::alerts::Density::Compact,
        cx,
    )
}
