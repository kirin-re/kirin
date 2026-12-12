//! Key bindings and the spelling of key presses.
//!
//! Kirin keeps the key bindings here and converts key presses to the spelling that the bindings
//! use.

mod chord;
mod keymap;

pub use chord::chords;
pub use keymap::{Keymap, Scopes};
