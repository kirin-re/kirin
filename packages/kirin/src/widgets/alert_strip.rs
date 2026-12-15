//! Alert strips above content.
//!
//! Workspace banners and notices inside panels use them.

use zgui::prelude::*;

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
    install_stylesheet("kirin-alert-strip", include_str!("alert_strip.css"));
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

/// Tone of an alert or notification. The icon and colors depend on the tone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tone {
    /// Work in progress, drawn with a spinner.
    Progress,
    Info,
    Warning,
    Error,
}

impl Tone {
    /// Returns the `data-tone` attribute value. Strips and notification cards use it to choose
    /// their colors.
    pub const fn key(self) -> &'static str {
        match self {
            Self::Progress => "progress",
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Error => "error",
        }
    }

    /// Returns the icon that marks an alert of this tone.
    pub const fn icon(self) -> &'static str {
        match self {
            Self::Progress => crate::widgets::icons::LOADER_CIRCLE,
            Self::Info => crate::widgets::icons::INFO,
            Self::Warning => crate::widgets::icons::TRIANGLE_ALERT,
            Self::Error => crate::widgets::icons::CIRCLE_X,
        }
    }
}
