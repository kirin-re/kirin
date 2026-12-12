//! Inventory panel of symbols, annotations, types, and memory regions.
//!
//! The Inventory panel lists the symbols, annotations, types, and memory regions of the program in
//! groups.

mod arrange;
mod entry;
mod group;
mod grouped;
mod items;
mod layout;
mod list;
mod model;
mod open;
mod rename;
mod sections;
mod tip;
mod view;

pub use model::Inventory;
pub use view::InventoryViewProps;
