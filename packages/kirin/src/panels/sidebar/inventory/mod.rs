//! Inventory panel of symbols, annotations, types, and memory regions.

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
