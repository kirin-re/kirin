//! A menubar title that opens on press, like menubars on the desktop.
//!
//! Pressing a title opens its menu, and pressing the title of the open menu closes it. While a menu
//! is open, moving the pointer onto another title switches to that menu, which zgui-ui already
//! handles.
//!
//! zgui-ui's `MenubarTrigger` toggles on click instead. Here the press opens or closes the menu,
//! and the click that follows toggles it back, so this trigger toggles once more to undo it.

use zgui::prelude::*;
use zgui::reactive::RenderEffect;
use zgui_ui::prelude::*;

use crate::Boxed;

#[component]
pub fn PressTrigger(title: &'static str) -> impl IntoView {
    let Some(menu) = MenubarMenuContext::current() else {
        return view! { MenubarTrigger {{title}} }.boxed();
    };
    // Whether the menu was open before the press: a press outside an open menu closes it in the
    // capture phase, ahead of this title's own listeners, and the effect has not seen that yet.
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
    // Only a click from the pointer: one from the keyboard names no button, and opens the menu.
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
