//! Forms, modal dialogs, prompts, and file pickers over a window.
//!
//! Forms appear as popovers at the item they edit, modal dialogs and prompts wait for the user's
//! choice, and file pickers open the desktop's file chooser.

mod form;
mod modal;
mod pick;
mod prompt;

pub use form::{Anchor, Form, FormHostProps, Rect, anchor_at_pointer, provide_anchor, show_form};
pub use modal::{Modal, ModalHostProps, modal_open, show_modal};
pub use pick::{PickFile, SaveFile, pick_file, save_file};
pub use prompt::{ButtonStyle, Choice, Decision, Prompt, show_prompt};
