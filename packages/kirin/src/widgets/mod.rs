//! Components shared by several screens.
//!
//! They include alert strips, notifications, dialogs, popovers, icons, tables, menus, the region
//! editor, and type completion.

pub mod alert_strip;
pub mod assembly;
pub mod cell_editor;
pub mod controls;
pub mod dialogs;
pub mod follow_menu;
pub mod graph;
mod icon;
pub mod layout_bar;
pub mod location_menu;
pub mod master_list;
pub mod notifications;
pub mod panel_state;
pub mod popover;
pub mod press;
pub mod region_editor;
pub mod scroll;
pub mod search_bar;
pub mod search_popover;
pub mod settings;
pub mod sidebar_row;
pub mod table;
pub mod type_input;
pub mod warnings;
pub mod wheel;
pub mod window;

pub use icon::{IconProps, icons};
