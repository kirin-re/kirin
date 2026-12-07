//! Finds the program a command acts on, which is the active program view of the window the command
//! ran in, and whether its project can accept an edit.

use std::path::PathBuf;

use crate::state::App;
use crate::state::commands::{CommandState, Invocation};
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

/// Returns the command state, disabled with a reason when no program view is active.
pub fn require_program(app: App, invocation: &Invocation) -> CommandState {
    match context(app, invocation) {
        Some(_) => CommandState::READY,
        None => CommandState::disabled("Open a program first"),
    }
}

/// Returns the command state, disabled with a reason when the project cannot take an edit.
pub fn require_knowledge(app: App, invocation: &Invocation) -> CommandState {
    let Some(context) = context(app, invocation) else {
        return CommandState::disabled("Open a program first");
    };
    match crate::project::knowledge::edit_blocker(&context.program.image) {
        Some(reason) => CommandState::disabled(reason),
        None => CommandState::READY,
    }
}
