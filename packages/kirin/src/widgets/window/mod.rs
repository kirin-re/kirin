//! The frame every Kirin window draws for itself: rounded corners, a border, resize edges, a
//! title bar and the window buttons.
//!
//! Kirin asks the desktop for no decorations, so that each window looks the same on every
//! desktop. [`WindowFrame`] goes outermost in a window, and [`WindowBar`] first inside it, unless
//! the window has a title bar of its own that holds [`WindowControls`].

mod controls;
mod grips;

pub use controls::{Side, WindowControlsProps};

use grips::GripsProps;
use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;

/// Creates the options for a Kirin window titled `title`.
///
/// The window has no desktop decorations, because [`WindowFrame`] draws them, and is transparent
/// outside its rounded corners.
pub fn options(title: impl Into<String>) -> WindowOptions {
    WindowOptions::new(title.into())
        .with_decorations(Decorations::None)
        .with_transparent(true)
}

/// Installs the window frame stylesheet in the current window.
fn install() {
    install_stylesheet("kirin-window", include_str!("window.css"));
}

/// If false, the window cannot be resized, so it has no resize edges and no Maximize button.
#[derive(Clone, Copy)]
struct Resizable(bool);

/// Frames a window's content with rounded corners, a border and resize edges.
///
/// The corners, the border and the edges drop away while the window is maximized or fullscreen.
/// `children` should be a single column with the `kirin-window__body` class.
#[component]
pub fn WindowFrame(#[prop(default = true)] resizable: bool, children: Children) -> impl IntoView {
    install();
    provide_context(Resizable(resizable));
    let window = use_window();
    let filled = move || window.maximized().get() || window.fullscreen().get().is_some();
    view! {
        box(class = "kirin-window", class:maximized = filled) {
            {children.into_view_once()}
            if move || resizable {
                Grips()
            }
        }
    }
}

/// Creates a window title bar: the title, then `children` as extra actions.
///
/// The window buttons sit on the sides the desktop puts them. Dragging the bar moves the window,
/// and double-clicking it maximizes the window.
#[component]
pub fn WindowBar(
    #[prop(into)] title: Signal<String, LocalStorage>,
    on_close: UnsyncCallback<()>,
    #[prop(into, default = Signal::stored_local(false))] close_disabled: Signal<bool, LocalStorage>,
    #[prop(optional)] children: Option<Children>,
) -> impl IntoView {
    install();
    let window = use_window();
    view! {
        row(class = "kirin-window__bar", on:pointer_down = window.move_drag_handler()) {
            WindowControls(side = Side::Start, on_close = on_close, close_disabled = close_disabled)
            text(class = "kirin-window__title kirin-ellipsis") {{move || title.get()}}
            row(class = "kirin-window__actions", on:pointer_down = window.no_drag_handler()) {
                {children.map(|children| children.into_view_once())}
            }
            WindowControls(side = Side::End, on_close = on_close, close_disabled = close_disabled)
        }
    }
}
