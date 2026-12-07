//! Dialogs of every kind: forms in popovers, separate windows for reference sheets and tables,
//! modal dialogs over a window, and the desktop's file pickers.

mod form;
mod modal;
mod pick;

pub use form::{Anchor, Form, FormHostProps, Rect, anchor_at_pointer, provide_anchor, show_form};
pub use modal::{Modal, ModalHostProps, modal_open, show_modal};
pub use pick::{PickFile, SaveFile, pick_file, save_file};
