//! The user edits names, comments, types, functions, signatures, and fields in forms.
//!
//! A form is either a popover over the item it edits or a window of its own, and both are built on
//! [`frame`]. [`register`] registers the commands that open the forms. Context menus call the forms
//! directly with the context on which they were opened.
//!
//! - [`annotation`] renames and comments the item at the cursor and comments functions.
//! - [`classify`] changes classifications, runs Change type, and seeds analysis.
//! - [`field`] renames and comments fields of user types.
//! - [`function`] creates, edits, and deletes functions.
//! - [`import`] provides the import wizards, Analysis options, recovery, and signature export.
//! - [`signature`] changes the type of a local and overrides the signature of a call.
pub mod annotation;
pub mod classify;
mod commands;
pub mod field;
pub mod frame;
pub mod function;
pub mod import;
pub mod knowledge;
pub mod signature;
pub mod style;

pub use commands::register;
