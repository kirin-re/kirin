//! Alert strips above content.
//!
//! An alert strip appears above content. Workspace banners and notices inside panels use it.

use zgui::prelude::*;

use super::Tone;
use crate::widgets::IconProps;

/// Amount of space that a strip takes.
///
/// Workspace banners use `Regular`. Notices inside a panel use `Compact`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Density {
    Regular,
    Compact,
}

/// Shows a strip with the icon of `tone`.
///
/// The strip also shows an optional title and a message. Its children are the actions.
#[component]
pub fn AlertStrip(
    tone: Tone,
    #[prop(into, optional)] title: Option<String>,
    #[prop(into)] message: Signal<String, LocalStorage>,
    #[prop(default = Density::Regular)] density: Density,
    #[prop(optional)] children: Option<Children>,
) -> impl IntoView {
    install_stylesheet("kirin-alert-strip", include_str!("strip.css"));
    let role = if matches!(tone, Tone::Error | Tone::Warning) {
        Role::Alert
    } else {
        Role::Status
    };
    view! {
        row(
            class = "kirin-strip",
            attr:data-tone = tone.key(),
            attr:data-density = if density == Density::Compact { "compact" } else { "regular" },
            a11y:role = role
        ) {
            Icon(icon = tone.icon(), class = "kirin-strip-icon")
            column(class = "kirin-strip-text") {
                {title.map(|title| view! { text(class = "kirin-strip-title") {{title}} })}
                text(class = "kirin-strip-message") {{move || message.get()}}
            }
            row(class = "kirin-strip-actions") {
                {children.map(|c| c.into_view_once())}
            }
        }
    }
}
