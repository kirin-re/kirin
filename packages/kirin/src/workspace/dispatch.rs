//! Runs commands. Keys, menus, the palette and buttons all go through here, so every command
//! follows the same rules about when it may run.

use crate::state::App;
use crate::widgets::alerts::Tone;
use kirin_app::commands::Target;
use zgui::prelude::*;

use crate::workspace::availability;
use crate::workspace::frame::Frame;
use crate::workspace::workspaces::Workspaces;

/// Runs command `id` as asked in the window `frame`.
///
/// A command that cannot run now says why in an Info toast there. A detached window hands a
/// command that targets the main window to its main window.
pub fn run(frame: Frame, id: &str) {
    // A snapshot: the command's availability and its run read state once, now.
    let _zone = zgui::reactive::enter_non_reactive_zone();
    let workspaces = Workspaces::get();
    if crate::project::cleanup::quitting() {
        return;
    }
    let app = App::get();
    let Some(workspace) = workspaces.workspace_untracked(frame.main) else {
        return;
    };
    let Some(command) = app.commands.command(id) else {
        frame.toast(Tone::Error, format!("Unknown command {id}"));
        return;
    };
    if command.discards_edits && app.hub.annotation_drafts.with_untracked(|d| !d.is_empty()) {
        frame.toast(Tone::Warning, "Save or cancel the decompiler edit first.");
        return;
    }
    let here = frame.handle();
    if let Some(reason) = availability::reason(workspace, id, here.clone()) {
        frame.toast(Tone::Info, reason);
        return;
    }
    if frame.is_detached() && command.target == Target::MainWindow {
        if let Some(handle) = workspace.frame.handle() {
            handle.focus();
        }
        run(workspace.frame, id);
        return;
    }
    app.commands.call(id, &workspace.invocation(here));
}
