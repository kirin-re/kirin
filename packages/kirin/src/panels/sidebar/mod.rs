//! The Inventory, Context and References panels, which sit in the sidebars and follow a program
//! view.

mod actions;
mod bound;
mod companion;
mod context;
mod inventory;
mod panel;
mod references;
pub mod register;

use crate::state::App;

pub use companion::{CONTEXT, INVENTORY, REFERENCES, Role};
pub use references::{ReferenceTable, ReferenceTableViewProps};
pub use register::add_panel;

/// Registers the Inventory, Context and References panel kinds and their commands.
///
/// The commands are `kirin.inventory`, `kirin.context`, `kirin.references-panel`, `kirin.strings`
/// and `kirin.references`.
/// It also registers Show references… for the shared location menu.
///
/// `main` calls it once at startup, after the program and decompiler panels register.
pub fn register(app: App) {
    register::register(app);
}
