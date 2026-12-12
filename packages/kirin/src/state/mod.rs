//! This module contains the state that every window and panel shares.
//!
//! [`App`] contains a handle to each part. The submodules define the parts: the hub of open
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
