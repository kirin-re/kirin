//! Forms and modal dialogs for editing, importing, analyzing, and exporting.
//!
//! A form is either a popover over the item it edits or a window of its own, and both are built on
//! [`frame`]. [`register`] registers the commands that open the forms. Context menus call the forms
//! directly with the context where they were opened.
//!
//! - [`analysis_options`] shows the Analysis options dialog.
//! - [`annotation`] renames and comments the item at the cursor and comments functions.
//! - [`classify`] disassembles, defines data, runs Change type, undefines, and seeds analysis.
//! - [`decompiler_overrides`] changes the type of a local and overrides the signature of a call.
//! - [`export_signatures`] exports FLIRT signatures and Function ID databases.
//! - [`function`] creates, edits, and deletes functions.
//! - [`import_archive`] picks members of a static library to import into one project.
//! - [`import_raw_binary`] runs the raw-binary import wizard.
//! - [`import_target`] asks whether to add an import to the current project or a new window.
//! - [`recovery`] offers crash reports and unsaved working copies at startup.
//! - [`type_field`] renames and comments fields of user types.

pub mod analysis_options;
pub mod annotation;
pub mod classify;
mod commands;
pub mod decompiler_overrides;
pub mod export_signatures;
pub mod frame;
pub mod function;
pub mod import_archive;
pub mod import_raw_binary;
pub mod import_target;
pub mod knowledge;
pub mod recovery;
pub mod style;
pub mod type_field;

pub use commands::register;
