//! Rows and headers that act on press.
//!
//! Rows and headers act on press instead of on release, as in desktop lists.
//!
//! The click that ends a press does nothing more. A keyboard click from Enter or Space on a focused
//! control still acts.

use zgui::prelude::*;

/// Returns `true` if `ev` is a press of the primary button.
pub fn primary_press(ev: &EventCx<'_, events::PointerDown>) -> bool {
    ev.button == Some(PointerButton::Primary)
}

/// Returns `true` if `ev` is a click from the keyboard.
///
/// zgui reports keyboard activation as a click with no button set. A pointer click reports the
/// button that was released.
pub fn keyboard_click(ev: &EventCx<'_, events::Click>) -> bool {
    ev.button.is_none()
}
