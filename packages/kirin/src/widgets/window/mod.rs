//! Frame that Kirin draws around every window.
//!
//! Kirin draws a frame around every window with corners, a border, resize edges, a title bar, and
//! window buttons.
//!
//! Every window draws its own title bar. On macOS, the desktop draws the rest of the frame
//! (corners, shadow, resize edges, and window buttons). The title bar leaves room for those
//! buttons. Other desktops give a window either the whole frame or none of it, so Kirin draws all
//! of it there.
//!
//! Place [`WindowFrame`] outermost in a window. Place [`WindowBar`] first inside it, unless the
//! window has a title bar of its own that contains [`WindowControls`](controls::WindowControls).

mod controls;
mod grips;

pub use controls::{Side, WindowControlsProps};

use grips::GripsProps;
use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;

/// If true, the desktop draws the frame and window buttons around Kirin's title bar. This is
/// the case on macOS.
pub const NATIVE_FRAME: bool = cfg!(target_os = "macos");

/// Height of a window title bar in CSS pixels. It matches `.kirin-window__bar` and
/// `.kirin-titlebar`.
const TITLE_BAR_HEIGHT: f32 = 32.0;

/// Creates the options for a Kirin window titled `title`.
///
/// On macOS, the window keeps the desktop frame without its title bar. Elsewhere, it has no desktop
/// decorations. [`WindowFrame`] draws the frame instead. The window is transparent outside its
/// rounded corners.
///
/// Every window sets its application ID to [`crate::APP_ID`] so that the desktop groups it under
/// Kirin's launcher entry and shows its icon.
pub fn options(title: impl Into<String>) -> WindowOptions {
    let options = WindowOptions::new(title.into()).with_application_id(crate::APP_ID);
    if NATIVE_FRAME {
        options
            .with_decorations(Decorations::NoTitleBar)
            .with_title_buttons(title_buttons(TITLE_BAR_HEIGHT))
    } else {
        options
            .with_decorations(Decorations::None)
            .with_transparent(true)
    }
}

/// Returns the position of the macOS window buttons over a top bar that is `band` CSS pixels tall.
///
/// The buttons are centered vertically in the band. The first one starts a short distance in from
/// the left edge. Other desktops ignore the returned value.
pub fn title_buttons(band: f32) -> TitleButtons {
    TitleButtons::new(12.0, band)
}

/// Installs the window frame stylesheet in the current window.
fn install() {
    install_stylesheet("kirin-window", include_str!("window.css"));
}

/// If false, the window cannot be resized, so it has no resize edges and no Maximize button.
#[derive(Clone, Copy)]
struct Resizable(bool);

/// Frames the content of a window with rounded corners, a border, and resize edges.
///
/// On macOS, the desktop draws the frame itself. Elsewhere, the frame is removed while the window
/// is maximized or fullscreen. `children` should be a single column with the `kirin-window__body`
/// class.
#[component]
pub fn WindowFrame(#[prop(default = true)] resizable: bool, children: Children) -> impl IntoView {
    install();
    provide_context(Resizable(resizable));
    let window = use_window();
    let unframed =
        move || NATIVE_FRAME || window.maximized().get() || window.fullscreen().get().is_some();
    view! {
        box(class = "kirin-window", class:unframed = unframed) {
            {children.into_view_once()}
            if move || resizable && !NATIVE_FRAME {
                Grips()
            }
        }
    }
}

/// Creates a window title bar with the title followed by `children` as extra actions.
///
/// The window buttons are on the sides that the button layout of the desktop picks. Dragging the
/// bar moves the window, and double-clicking it maximizes or restores the window.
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
