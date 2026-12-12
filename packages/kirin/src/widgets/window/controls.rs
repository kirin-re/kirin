//! Minimize, maximize, and close buttons in the order of the desktop.
//!
//! The window buttons (minimize, maximize, and close) are laid out in the order that the desktop
//! specifies. Maximize turns into restore while the window is maximized.
//!
//! On macOS, the desktop draws its own buttons. The title bar only leaves room for them.

use crate::state::App;
use crate::state::button_layout::TitleButton;
use crate::widgets::{IconProps, icons};
use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;
use zgui_ui::prelude::*;

use super::{NATIVE_FRAME, Resizable};
use crate::Boxed;

/// One end of a title bar.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Start,
    End,
}

/// Shows the window buttons that the desktop puts at `side` of the title bar.
///
/// Shows nothing where the platform offers no window buttons, or where the layout puts none at
/// `side`. Closing goes through `on_close`, which may first ask about unsaved changes.
///
/// On macOS, only the room that the desktop buttons take at the start of the bar is shown. In full
/// screen, the desktop moves its buttons to the menu bar, so no room is kept.
#[component]
pub fn WindowControls(
    side: Side,
    on_close: UnsyncCallback<()>,
    #[prop(into, default = Signal::stored_local(false))] close_disabled: Signal<bool, LocalStorage>,
) -> impl IntoView {
    let window = use_window();
    if NATIVE_FRAME {
        let room = move || side == Side::Start && window.fullscreen().get().is_none();
        return view! {
            if move || room() {
                box(class = "kirin-window-controls kirin-window-controls--native", attr:data-side = "start") {}
            }
        }
        .boxed();
    }
    let offered = window.capabilities().window_controls;
    let layout = App::get().button_layout;
    let resizable = use_context::<Resizable>().is_none_or(|r| r.0);
    let buttons = move || {
        layout.with(|layout| {
            let buttons = match side {
                Side::Start => &layout.start,
                Side::End => &layout.end,
            };
            buttons
                .iter()
                .copied()
                .filter(|b| resizable || *b != TitleButton::Maximize)
                .collect::<Vec<_>>()
        })
    };
    view! {
        if move || offered && !buttons().is_empty() {
            row(
                class = "kirin-window-controls",
                attr:data-side = match side {
                    Side::Start => "start",
                    Side::End => "end",
                },
                on:pointer_down = window.no_drag_handler()
            ) {
                for button in move || buttons(), key = |button: &TitleButton| *button {
                    WindowControl(button = button, on_close = on_close, close_disabled = close_disabled)
                }
            }
        } else {}
    }
    .boxed()
}

#[component]
fn WindowControl(
    button: TitleButton,
    on_close: UnsyncCallback<()>,
    close_disabled: Signal<bool, LocalStorage>,
) -> impl IntoView {
    let window = use_window();
    let maximized = window.maximized();
    let (icon, label): (
        Signal<&'static str, LocalStorage>,
        Signal<String, LocalStorage>,
    ) = match button {
        TitleButton::Minimize => (icons::MINUS.into(), "Minimize".to_owned().into()),
        TitleButton::Maximize => (
            Signal::derive_local(move || {
                if maximized.get() {
                    icons::COPY
                } else {
                    icons::SQUARE
                }
            }),
            Signal::derive_local(move || {
                if maximized.get() {
                    "Restore"
                } else {
                    "Maximize"
                }
                .to_owned()
            }),
        ),
        TitleButton::Close => (icons::X.into(), "Close".to_owned().into()),
    };
    let disabled =
        Signal::derive_local(move || button == TitleButton::Close && close_disabled.get());
    let click = move |_: &mut EventCx<'_, events::Click>| match button {
        TitleButton::Minimize => window.minimize(),
        TitleButton::Maximize => window.toggle_maximized(),
        TitleButton::Close => on_close.run(()),
    };
    view! {
        Button(
            variant = ButtonVariant::Ghost,
            size = ButtonSize::IconXs,
            class = "kirin-window-control",
            disabled = disabled,
            a11y:label = move || label.get(),
            on:click = click
        ) {
            box(class = "kirin-window-control__disc") {
                Icon(icon = icon)
            }
        }
    }
}
