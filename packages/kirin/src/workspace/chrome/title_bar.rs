//! The title bar of a main window, with the wordmark, the menubar and the window buttons.
//!
//! When the menubar doesn't fit, a ☰ button replaces it. Dragging empty space moves the window, and
//! double-clicking it maximizes the window.

use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;

use crate::widgets::window::{Side, WindowControlsProps};
use crate::workspace::frame::Workspace;
use crate::workspace::menus::{MenuBarProps, MenuOverflowProps};

/// Returns true if the menus are collapsed because they do not fit beside the wordmark.
///
/// The menus' own width is measured from a hidden copy, so it is known while they are collapsed
/// too. It is compared with the room the title bar leaves them.
///
/// Collapsing puts the ☰ button first, which takes a little room. A window must therefore grow
/// past the width where the menus collapsed before they show again, so they never flicker between
/// the two.
fn collapsed(natural: Option<f32>, available: Option<f32>) -> bool {
    match (natural, available) {
        (Some(natural), Some(available)) if natural > 0.0 && available > 0.0 => natural > available,
        // Nothing measured yet: show the bar.
        _ => false,
    }
}

#[component]
pub fn TitleBar(workspace: Workspace) -> impl IntoView {
    let window = use_window();
    let slot = NodeRef::new();
    let measure = NodeRef::new();
    let available = slot.observe_border_size();
    let natural = measure.observe_border_size();
    let collapsed = Memo::new(move |_| {
        !crate::workspace::native_menu::NATIVE
            && collapsed(
                natural.get().map(|s| s.width.0),
                available.get().map(|s| s.width.0),
            )
    });
    let drag = window.move_drag_handler();
    let keep = {
        let window = window.clone();
        move || window.no_drag_handler()
    };
    let keep_menus = keep.clone();
    let close = UnsyncCallback::new(move |()| crate::workspace::projects::close_window(workspace));
    view! {
        row(class = "kirin-titlebar", on:pointer_down = drag) {
            WindowControls(side = Side::Start, on_close = close)
            if move || collapsed.get() {
                box(class = "kirin-titlebar__overflow", on:pointer_down = keep()) {
                    MenuOverflow(workspace = workspace)
                }
            }
            row(class = "kirin-wordmark", a11y:label = "Kirin") {
                text {"K"} text {"I"} text {"R"} text {"I"} text {"N"}
            }
            box(class = "kirin-titlebar__menus", node_ref = slot) {
                if move || !crate::workspace::native_menu::NATIVE && !collapsed.get() {
                    box(class = "kirin-titlebar__menubar", on:pointer_down = keep_menus()) {
                        MenuBar(workspace = workspace)
                    }
                }
                // The menus' natural width, measured where nobody sees them.
                row(class = "kirin-titlebar__measure", node_ref = measure, a11y:hidden = true) {
                    {kirin_app::commands::MENUS
                        .iter()
                        .map(|menu| view! { text(class = "kirin-titlebar__measure-item") {{menu.title}} }.into_view())
                        .collect::<Vec<_>>()}
                }
            }
            WindowControls(side = Side::End, on_close = close)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::collapsed;

    #[test]
    fn menus_collapse_only_once_measured_and_too_wide() {
        assert!(!collapsed(None, Some(100.0)));
        assert!(!collapsed(Some(300.0), None));
        assert!(!collapsed(Some(300.0), Some(400.0)));
        assert!(collapsed(Some(300.0), Some(200.0)));
    }
}
