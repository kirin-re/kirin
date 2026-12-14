//! Components shared by several screens.
//!
//! They include alerts, dialogs, icons, tables, menus, the region editor, and type completion. They
//! contain no application state.

pub mod alerts;
pub mod assembly;
pub mod controls;
pub mod dialogs;
pub mod extension_ui;
pub mod fields;
mod icon;
pub mod location_menu;
pub mod master_list;
pub mod panel_state;
pub mod press;
pub mod region_editor;
pub mod scroll;
pub mod search_bar;
pub mod search_popover;
pub mod settings;
pub mod sidebar_row;
pub mod source_menu;
pub mod table;
pub mod type_input;
pub mod warnings;
pub mod wheel;
pub mod window;

pub use icon::{IconProps, icons};
