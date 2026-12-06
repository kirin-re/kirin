//! The Inventory and Context panels, which sit in the sidebars and follow a program view.

mod actions;
mod bound;
mod companion;
mod context;
mod inventory;
mod panel;
pub mod register;

use crate::state::App;

pub use companion::{CONTEXT, INVENTORY, Role};
pub use register::add_panel;

/// Registers the Inventory and Context panel kinds and their commands.
///
/// The commands are `kirin.inventory`, `kirin.context`, `kirin.strings` and `kirin.references`.
/// It also registers Show references… for the shared location menu.
///
/// `main` calls it once at startup, after the program and decompiler panels register.
pub fn register(app: App) {
    register::register(app);
}
