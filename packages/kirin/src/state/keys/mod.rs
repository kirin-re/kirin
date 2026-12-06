//! Key bindings, and the conversion from key presses to the spelling the bindings use.

mod chord;
mod keymap;

pub use chord::chords;
pub use keymap::{Keymap, Scopes};
