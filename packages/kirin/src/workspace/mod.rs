//! The workspace contains the main windows and everything in them except the panels.
//!
//! This includes the window chrome, menus, the dock, the session, the palette, and the flows for
//! opening, importing, and saving projects.

pub mod availability;
pub mod chrome;
pub mod commands;
pub mod detached;
pub mod dispatch;
pub mod dock_host;
pub mod file_drop;
pub mod frame;
pub mod import;
pub mod keys;
pub mod layout;
pub mod menu_trigger;
pub mod menus;
pub mod native_menu;
pub mod palette;
pub mod panel_kinds;
pub mod panel_movement;
pub mod projects;
pub mod prompt;
pub mod recent;
pub mod session;
pub mod shell;
pub mod startup;
pub mod tabs;
pub mod views;
pub mod welcome;
pub mod workspaces;
