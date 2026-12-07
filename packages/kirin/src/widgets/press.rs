//! Makes rows and headers act on press, as desktop lists do, instead of on release.
//!
//! The click at the end of the press does nothing more. A click from the keyboard, with Enter or
//! Space on a focused control, still acts.

use zgui::prelude::*;

/// Returns true if `ev` is a press of the primary button.
pub fn primary_press(ev: &EventCx<'_, events::PointerDown>) -> bool {
    ev.button == Some(PointerButton::Primary)
}

/// Returns true if `ev` is a click from the keyboard.
///
/// An activation that the framework makes for Enter or Space names no button, while a click from
/// the pointer names the button that was released.
pub fn keyboard_click(ev: &EventCx<'_, events::Click>) -> bool {
    ev.button.is_none()
}
