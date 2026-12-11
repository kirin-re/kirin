//! Finds the program a command acts on, which is the active program view of the window the command
//! ran in.

use std::path::PathBuf;

use crate::state::App;
use crate::state::commands::Invocation;
use kirin_app::context::ProgramContext;
use kirin_app::navigation::PanelId;

/// Returns the active program view of the window the command ran in.
pub fn panel(app: App, invocation: &Invocation) -> Option<PanelId> {
    app.hub.active_panel(invocation.window)
}

/// Returns the context that the active program view shows.
pub fn context(app: App, invocation: &Invocation) -> Option<ProgramContext> {
    app.hub.active_context(invocation.window)
}

/// Returns the file the engine reads for the active view's program, once known.
pub fn source(app: App, panel: PanelId) -> Option<PathBuf> {
    crate::panels::program::source(app, panel)
}
