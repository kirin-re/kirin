//! Panels bound to a program view to show its context.
//!
//! A bound panel displays information about a program view. Some panels, such as Context and
//! References, show the view's selection; others, such as Inventory, Strings, and Types, show
//! its program. Both kinds link and unlink with the same toggle:
//!
//! - A linked panel follows its window's active program view, or the view it was opened from.
//! - An unlinked panel keeps the selection and program revision it had when unlinked.
//!
//! Each bound panel kind has its own module under `panels` and registers itself with a [`Kind`].
//! This module provides what they share: the binding, the frame, the toolbar controls, and the
//! model for panels that edit one image at a time.

pub mod actions;
mod binding;
mod controls;
mod frame;
mod image;
mod kind;

pub use binding::Bound;
pub use controls::{BoundToggleProps, UndoButtonProps};
pub use image::ImageModel;
pub use kind::{
    Kind, State, add, add_in, needs_program, register, register_owned, reveal, show_for,
};
