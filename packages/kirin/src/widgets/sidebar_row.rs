//! Lays out a sidebar list row for the Inventory and the Types window.
//!
//! A row has an optional colored icon, an optional muted kind column, the name, and a muted
//! trailing value such as an address or a size.

use gpui_kit::{
    component::{ActiveTheme, Icon, Sizable},
    prelude::FluentBuilder,
    *,
};

/// Width of the kind column (`struct`, `union`, `enum`).
pub const KIND_WIDTH: f32 = 48.;

/// Returns the content of a sidebar row.
///
/// If `mono_name` is true, the name uses the monospace font.
pub fn content(
    icon: Option<(gpui_kit::assets::IconName, Hsla)>,
    kind: Option<SharedString>,
    name: impl Into<SharedString>,
    mono_name: bool,
    trailing: impl Into<SharedString>,
    cx: &App,
) -> Div {
    let theme = cx.theme();
    div()
        .w_full()
        .flex()
        .items_center()
        .gap_2()
        .text_xs()
        .text_left()
        .pl_1()
        .overflow_hidden()
        .when_some(icon, |row, (icon, color)| {
            row.child(Icon::new(icon).xsmall().flex_shrink_0().text_color(color))
        })
        .when_some(kind, |row, kind| {
            row.child(
                div()
                    .w(px(KIND_WIDTH))
                    .flex_shrink_0()
                    .text_color(theme.muted_foreground)
                    .child(kind),
            )
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_ellipsis()
                .when(mono_name, |name| {
                    name.font_family(cx.theme().mono_font_family.clone())
                })
                .child(name.into()),
        )
        .child(
            div()
                .flex_shrink_0()
                // A long trailing value, such as the library of an import, truncates before it
                // crowds out the name.
                .max_w(relative(0.45))
                .text_ellipsis()
                .font_family(cx.theme().mono_font_family.clone())
                .text_color(theme.muted_foreground)
                .child(trailing.into()),
        )
}
