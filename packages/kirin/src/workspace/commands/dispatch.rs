//! Running commands for keys, menus, the palette, and buttons.
//!
//! Every command goes through this module, so all commands follow the same rules about when they
//! may run.

use crate::state::App;
use crate::widgets::notifications::Tone;
use kirin_app::commands::Target;
use kirin_app::extensions::{InvocationSource, Subject};
use zgui::prelude::*;

use crate::workspace::commands::availability;
use crate::workspace::dock::workspaces::Workspaces;
use crate::workspace::frame::Frame;

/// Runs command `id` as requested from the window `frame`.
///
/// A command that cannot run now shows its reason in an Info toast in that window. When `frame` is
/// a detached window and the command targets the main window, the main window runs it instead.
pub fn run(frame: Frame, id: &str) {
    run_with(frame, id, None, InvocationSource::MainMenu);
}

/// Runs command `id` from `frame` with an explicit `subject` and `source` (RFC 0002, RFC 0008).
pub fn run_with(frame: Frame, id: &str, subject: Option<Subject>, source: InvocationSource) {
    // Reads in this zone are untracked, so the availability check and run both use the current
    // state.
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
        frame.toast(Tone::Error, tr!("workspace-unknown-command", id = id));
        return;
    };
    if command.discards_edits && app.hub.annotation_drafts.with_untracked(|d| !d.is_empty()) {
        frame.toast(Tone::Warning, tr!("finish-decompiler-edit"));
        return;
    }
    let here = frame.handle();
    if let Some(reason) =
        availability::reason_for(workspace, id, here.clone(), subject.as_ref(), source)
    {
        frame.toast(Tone::Info, reason);
        return;
    }
    if frame.is_detached() && command.target == Target::MainWindow {
        if let Some(handle) = workspace.frame.handle() {
            handle.focus();
        }
        run_with(workspace.frame, id, subject, source);
        return;
    }
    app.commands
        .call(id, &workspace.invocation_with(here, subject, source));
}
