//! Inventory, Context, and References panels, which follow a program view in the sidebars.

mod actions;
mod bound;
mod companion;
mod context;
mod inventory;
mod panel;
mod references;
pub mod register;

pub use companion::{CONTEXT, INVENTORY, REFERENCES, Role};
pub use references::{ReferenceTable, ReferenceTableViewProps};
pub use register::{add_panel, register};
