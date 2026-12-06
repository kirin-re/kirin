//! State shared by every window and panel.
//!
//! [`App`] holds handles to all of it: the hub of open programs and projects, panel models,
//! commands, key bindings, preferences, single-instance windows and background tasks.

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
