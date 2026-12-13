//! Panels that are bound to a program view and show its context.
//!
//! A bound panel shows information about a program view. Some panels, such as Context and
//! References, show the selection of the view. Others, such as Inventory, Strings, and Types, show
//! its program. Either kind is linked or unlinked with the same toggle:
//!
//! - A linked panel follows the active program view of its window, or the view from which it was
//!   opened.
//! - An unlinked panel keeps the selection and program revision that it had when it was unlinked.
//!
//! Each kind of bound panel has its own module under `panels` and registers itself with a [`Kind`].
//! This module holds what the kinds share: the binding, the frame, the toolbar controls, and the
//! model of panels that edit one image at a time.

pub mod actions;
mod binding;
mod controls;
mod frame;
mod image;
mod kind;

pub use binding::Bound;
pub use controls::{BoundToggleProps, UndoButtonProps};
pub use image::ImageModel;
pub use kind::{Kind, State, add, needs_program, register, reveal, show_for};
