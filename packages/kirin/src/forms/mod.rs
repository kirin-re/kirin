//! Forms for editing names, comments, types, functions, signatures and fields.
//!
//! A form is either a small window ([`frame`]) or a popover over the item it edits. [`register`]
//! registers the commands that open them, and context menus call the forms directly with the
//! context they were opened on.
//!
//! - [`annotation`] renames and comments the item at the cursor, and comments functions.
//! - [`classify`] changes classifications, runs Change type, and seeds analysis.
//! - [`field`] renames and comments fields of user types.
//! - [`function`] creates, edits and deletes functions.
//! - [`import`] holds the import wizards, Analysis options, recovery and signature export.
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

use crate::state::App;

/// Registers the forms' commands.
///
/// Called once at startup.
pub fn register(app: App) {
    commands::register(app);
}
