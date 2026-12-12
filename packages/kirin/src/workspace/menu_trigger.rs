//! Menubar titles that open on press.
//!
//! A menubar title opens on press, as in desktop menubars.
//!
//! Pressing a title opens its menu, and pressing the title of the open menu closes it. While a menu
//! is open, moving the pointer onto another title switches to that menu, which zgui-ui already
//! handles.
//!
//! zgui-ui's `MenubarTrigger` toggles its menu on click. This trigger opens or closes the menu on
//! press, so the click that follows would toggle it back. The undo handler below toggles once more
//! to cancel that.

use zgui::prelude::*;
use zgui::reactive::RenderEffect;
use zgui_ui::prelude::*;

use crate::Boxed;

/// Renders a menubar title that opens its menu on a primary press.
///
/// Outside a menubar menu, it renders a plain `MenubarTrigger`.
#[component]
pub fn PressTrigger(title: &'static str) -> impl IntoView {
    let Some(menu) = MenubarMenuContext::current() else {
        return view! { MenubarTrigger {{title}} }.boxed();
    };
    // If true, the menu was open before the press. A press outside an open menu closes it in the
    // capture phase before the listeners of this title run. The tracking effect has not caught up
    // yet at that point.
    let was_open = StoredValue::new_local(false);
    let tracking = {
        let menu = menu.clone();
        RenderEffect::new(move |_| was_open.set_value(menu.is_open()))
    };
    on_cleanup_local(move || drop(tracking));
    let press = {
        let menu = menu.clone();
        move |ev: &mut EventCx<'_, events::PointerDown>| {
            if ev.button != Some(PointerButton::Primary) {
                return;
            }
            if was_open.get_value() {
                menu.close();
            } else {
                menu.open();
            }
        }
    };
    // zgui reports keyboard activation as a click with no button set. That click already opens the
    // menu through zgui-ui's toggle, so only pointer clicks are undone here.
    let undo_click = move |ev: &mut EventCx<'_, events::Click>| {
        if ev.button.is_some() {
            menu.toggle();
        }
    };
    view! {
        MenubarTrigger(on:pointer_down = press, on:click = undo_click) {{title}}
    }
    .boxed()
}
