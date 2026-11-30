//! One alert vocabulary for strips, toasts and the status bar.
//!
//! - **Strips** sit above content: workspace banners (import progress and
//!   failures, layout and session problems) and compact panel notices. They
//!   persist until the condition ends or the user dismisses them.
//! - **Toasts** report a user action that could not happen right now. They use
//!   the same tones, icons and colours, and hide themselves.
//! - **The status bar** shows ambient state only: background analysis and running
//!   tasks. It never carries errors, which would be easy to miss there.
use gpui_kit::{
    component::{
        ActiveTheme, Icon, IconName, Sizable, WindowExt,
        notification::{Notification, NotificationType},
        spinner::Spinner,
    },
    prelude::FluentBuilder,
    *,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// Work in progress; shows a spinner.
    Progress,
    Info,
    Warning,
    Error,
}
impl Tone {
    /// The same icons and colours as toasts of the corresponding type.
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

/// Workspace banners are `Regular`; notices inside a panel are `Compact`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Density {
    Regular,
    Compact,
}

/// A strip: icon, optional bold title, message. Append action buttons as children.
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

/// A short-lived message about an action that could not complete.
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
