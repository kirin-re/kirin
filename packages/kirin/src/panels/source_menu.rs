//! Source-binding selector for panels that follow a program view.

use gpui_kit::component::{
    ActiveTheme, Disableable, Sizable,
    button::{Button, ButtonVariants},
    menu::{PopupMenu, PopupMenuItem},
};
use gpui_kit::*;
use kirin_app::{context::BoundContext, navigation::Binding};

/// Returns the panel header button that toggles whether the panel follows the program view.
///
/// The icon shows the current binding, and the tooltip names the action that a click performs.
pub fn binding_toggle<T: 'static>(
    state: &BoundContext,
    enabled: bool,
    cx: &Context<T>,
    on_change: fn(&mut T, SourceMode, &mut Context<T>),
) -> impl IntoElement {
    use gpui_kit::assets::IconName;
    let mode = next_mode(state);
    let icon = match mode {
        SourceMode::Linked => IconName::Unlink,
        SourceMode::Unlinked => IconName::Link,
    };
    let weak = cx.entity().downgrade();
    div()
        .id("source-binding-toggle")
        .ml_1()
        .flex_shrink_0()
        // Keep the dock header's drag handling out of this small click target.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            Button::new("toggle-program-link")
                .xsmall()
                .ghost()
                .w(px(20.))
                .h(px(20.))
                .text_color(cx.theme().muted_foreground)
                .icon(icon)
                .tooltip(mode.label())
                .accessibility_label(mode.label())
                .disabled(!enabled || !mode.available(state))
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    let _ = weak.update(cx, |this, cx| on_change(this, mode, cx));
                }),
        )
}

/// Mode that decides which source a source panel shows.
#[derive(Clone, Copy)]
pub enum SourceMode {
    Linked,
    Unlinked,
}
impl SourceMode {
    fn label(self) -> &'static str {
        match self {
            Self::Linked => "Follow program view",
            Self::Unlinked => "Unfollow program view",
        }
    }

    fn available(self, state: &BoundContext) -> bool {
        matches!(self, Self::Linked) || state.retained.is_some()
    }

    /// Switches the context to this mode.
    pub fn apply(self, context: &mut BoundContext) {
        match self {
            Self::Linked => context.set_linked(true),
            Self::Unlinked => context.set_linked(false),
        }
    }
}

fn next_mode(state: &BoundContext) -> SourceMode {
    match state.binding {
        Binding::Pinned { .. } => SourceMode::Linked,
        Binding::FollowActive | Binding::FollowView(_) => SourceMode::Unlinked,
    }
}

/// Appends the source binding section to a panel context menu.
///
/// The section names the retained source location, if any, and offers the follow toggle.
pub fn source_menu<T: 'static>(
    mut menu: PopupMenu,
    state: &BoundContext,
    cx: &Context<T>,
    on_change: fn(&mut T, SourceMode, &mut Context<T>),
) -> PopupMenu {
    let mode = next_mode(state);
    let weak = cx.entity().downgrade();
    menu = menu.separator();

    if let Some(context) = &state.retained {
        menu = menu.label(format!(
            "{} at 0x{:x}{}",
            context.program.name,
            context.address(),
            if state.source_closed {
                " (source closed)"
            } else {
                ""
            },
        ));
    }
    menu.item(
        PopupMenuItem::new(mode.label())
            .checked(!matches!(state.binding, Binding::Pinned { .. }))
            .disabled(!mode.available(state))
            .on_click(move |_, _, cx| {
                let _ = weak.update(cx, |this, cx| on_change(this, mode, cx));
            }),
    )
}
