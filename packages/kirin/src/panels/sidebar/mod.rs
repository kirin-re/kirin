//! Inventory, Context, and References panels in the sidebars.
//!
//! The Inventory, Context, and References panels are shown in the sidebars and follow a program
//! view.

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
