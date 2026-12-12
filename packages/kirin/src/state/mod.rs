//! State shared by every window and panel.
//!
//! [`App`] holds a handle to each part. The submodules define the parts, such as the hub of open
//! programs and projects, the panel models, the commands, the key bindings, and the background
//! tasks.

pub mod app;
pub mod button_layout;
pub mod commands;
pub mod dialog_windows;
pub mod hub;
pub mod keys;
pub mod panels;
pub mod prefs;
pub mod reactive;
pub mod retire;
pub mod tasks;

pub use app::App;
