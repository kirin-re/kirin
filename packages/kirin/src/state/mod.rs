//! State that every window and panel shares.
//!
//! [`App`] contains a handle to each part. The submodules define the parts: the hub of open
//! programs and projects, panel models, commands, key bindings, and background tasks.

pub mod app;
pub mod button_layout;
pub mod commands;
pub mod dialog_windows;
pub mod hub;
pub mod keys;
pub mod menus;
pub mod owner;
pub mod panels;
pub mod prefs;
pub mod reactive;
pub mod retire;
pub mod tasks;

pub use app::App;
