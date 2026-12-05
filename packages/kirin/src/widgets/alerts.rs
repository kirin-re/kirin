//! Defines the alert tones, strips and toasts shared by the workspace, panels and forms.
//!
//! - **Strips** sit above content. They serve as workspace banners, such as import progress
//!   and failures or layout and session problems, and as compact panel notices. They persist
//!   until the condition ends or the user dismisses them.
//! - **Toasts** report a user action that could not happen right now. They use the same
//!   tones, icons and colors, and hide themselves.
//! - **The status bar** shows ambient state only, such as background analysis and running
//!   tasks. It never shows errors, because they would be easy to miss there.

use gpui_kit::{
    component::{
        ActiveTheme, Icon, IconName, Sizable, WindowExt,
        notification::{Notification, NotificationType},
        spinner::Spinner,
    },
    prelude::FluentBuilder,
    *,
};

/// Severity of an alert, which selects its icon and color.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// Work in progress, shown with a spinner.
    Progress,
    Info,
    Warning,
    Error,
}
impl Tone {
    /// Returns the icon for this tone, matching the icon of the corresponding toast type.
    ///
    /// If `compact` is true, the icon uses the extra-small size.
    pub fn icon(self, compact: bool, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let icon = |name: IconName, color: Hsla| {
            let icon = Icon::new(name).text_color(color);
            if compact { icon.xsmall() } else { icon.small() }.into_any_element()
        };

        match self {
            Self::Progress => if compact {
                Spinner::new().xsmall()
            } else {
                Spinner::new().small()
            }
            .into_any_element(),
            Self::Info => icon(IconName::Info, theme.info),
            Self::Warning => icon(IconName::TriangleAlert, theme.warning),
            Self::Error => icon(IconName::CircleX, theme.danger),
        }
    }

    fn tint(self, cx: &App) -> Option<Hsla> {
        match self {
            Self::Warning => Some(cx.theme().warning.opacity(0.08)),
            Self::Error => Some(cx.theme().danger.opacity(0.08)),
            Self::Progress | Self::Info => None,
        }
    }
}

/// Size of a strip.
///
/// Workspace banners use `Regular`. Notices inside a panel use `Compact`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Density {
    Regular,
    Compact,
}

/// Returns a strip with an icon, an optional bold title and a message.
///
/// Callers append action buttons as children.
pub fn strip(
    tone: Tone,
    title: Option<SharedString>,
    message: impl Into<SharedString>,
    density: Density,
    cx: &App,
) -> Div {
    let compact = density == Density::Compact;
    let theme = cx.theme();
    div()
        .flex()
        .items_center()
        .gap_2()
        .flex_shrink_0()
        .when(compact, |strip| strip.px_2().py_1().text_xs())
        .when(!compact, |strip| strip.px_3().py_1p5().text_sm())
        .border_b_1()
        .border_color(theme.border)
        .when_some(tone.tint(cx), |strip, tint| strip.bg(tint))
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .flex_shrink_0()
                .w(if compact { px(12.) } else { px(16.) })
                .child(tone.icon(compact, cx)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_color(if tone == Tone::Error || tone == Tone::Warning {
                    theme.foreground
                } else {
                    theme.muted_foreground
                })
                .when_some(title, |text, title| {
                    text.child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.foreground)
                            .child(title),
                    )
                })
                .child(message.into()),
        )
}

/// Shows a toast about the outcome of a user action.
///
/// Warnings and errors are also written to the log.
pub fn toast(window: &mut Window, tone: Tone, message: impl Into<SharedString>, cx: &mut App) {
    let message = message.into();

    match tone {
        Tone::Error => log::error!(target: "kirin::ui", "{message}"),
        Tone::Warning => log::warn!(target: "kirin::ui", "{message}"),
        _ => {}
    }
    let kind = match tone {
        Tone::Progress | Tone::Info => NotificationType::Info,
        Tone::Warning => NotificationType::Warning,
        Tone::Error => NotificationType::Error,
    };
    window.push_notification(Notification::new().message(message).with_type(kind), cx);
}
