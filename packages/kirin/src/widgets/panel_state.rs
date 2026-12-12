//! All panels use these loading, empty, and notice states so that they show waiting and failure in
//! the same way.
//!
//! - [`Loading`] and [`EmptyState`] replace the content of a panel while it has nothing to show.
//! - [`Notice`] is a slim strip above content that is still shown (for example, text that is stale
//!   or being refreshed).

use crate::widgets::alerts::{AlertStripProps, Density};
use crate::widgets::{IconProps, icons};
use zgui::prelude::*;
use zgui_ui::prelude::*;

/// Tone of an empty state or a notice. Use `Warning` when something went wrong.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tone {
    #[default]
    Neutral,
    Warning,
}

fn install() {
    install_stylesheet("kirin-panel-state", include_str!("panel_state.css"));
}

/// Shows that a panel is waiting for content. Draws a spinner, a title, and an optional detail.
#[component]
pub fn Loading(
    #[prop(into)] title: Signal<String, LocalStorage>,
    #[prop(into, optional)] detail: Option<Signal<String, LocalStorage>>,
) -> impl IntoView {
    install();
    view! {
        Empty(class = "kirin-panel-state", a11y:role = Role::Status) {
            EmptyHeader {
                EmptyMedia(variant = EmptyMediaVariant::Icon) { Spinner() }
                EmptyTitle {{move || title.get()}}
                {detail.map(|detail| AnyView::new(view! { EmptyDescription {{move || detail.get()}} }))}
            }
        }
    }
}

/// Shows that a panel has nothing to show, either because of the situation or because something
/// failed.
///
/// The icon comes from [`crate::widgets::icons`], and `tone` is `Warning` when something failed.
#[component]
pub fn EmptyState(
    #[prop(default = icons::INBOX)] icon: &'static str,
    #[prop(optional)] tone: Tone,
    #[prop(into)] title: Signal<String, LocalStorage>,
    #[prop(into, optional)] detail: Option<Signal<String, LocalStorage>>,
) -> impl IntoView {
    install();
    let tone = match tone {
        Tone::Neutral => "neutral",
        Tone::Warning => "warning",
    };
    view! {
        Empty(class = "kirin-panel-state", attr:data-tone = tone) {
            EmptyHeader {
                EmptyMedia(variant = EmptyMediaVariant::Icon) {
                    Icon(icon = icon, class = "kirin-panel-state-icon")
                }
                EmptyTitle {{move || title.get()}}
                {detail.map(|detail| AnyView::new(view! { EmptyDescription {{move || detail.get()}} }))}
            }
        }
    }
}

/// Shows a strip above content that is still displayed (for example, text that is refreshing or
/// stale).
///
/// While `busy` is true, the strip uses the progress tone, which shows a spinner.
#[component]
pub fn Notice(
    #[prop(into)] text: Signal<String, LocalStorage>,
    #[prop(optional)] tone: Tone,
    #[prop(default = false)] busy: bool,
) -> impl IntoView {
    let tone = match (busy, tone) {
        (true, _) => crate::widgets::alerts::Tone::Progress,
        (false, Tone::Neutral) => crate::widgets::alerts::Tone::Info,
        (false, Tone::Warning) => crate::widgets::alerts::Tone::Warning,
    };
    view! {
        AlertStrip(tone = tone, message = text, density = Density::Compact) {
        }
    }
}
