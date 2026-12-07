//! Runs commands. Keys, menus, the palette and buttons all go through here, so every command
//! follows the same rules about when it may run.

use crate::state::App;
use crate::widgets::alerts::Tone;
use zgui::prelude::*;

use crate::workspace::availability;
use crate::workspace::frame::Frame;
use crate::workspace::workspaces::Workspaces;

/// Commands a detached window hands to its main window.
///
/// They arrange the main dock or open the default panels there.
const FORWARDED: &[&str] = &[
    "kirin.move-panel",
    "kirin.reset-layout",
    "kirin.restore-layout",
    "kirin.decompiler",
    "kirin.show-decompiler",
    "kirin.inventory",
    "kirin.context",
    "kirin.references-panel",
    "kirin.program-view",
];

/// Runs command `id` as asked in the window `frame`.
///
/// A command that cannot run now says why in an Info toast there.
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
    if availability::DISCARDING.contains(&id)
        && app.hub.annotation_drafts.with_untracked(|d| !d.is_empty())
    {
        frame.toast(Tone::Warning, "Save or cancel the decompiler edit first.");
        return;
    }
    if !app.commands.exists(id) {
        frame.toast(Tone::Error, format!("No handler for command {id}"));
        return;
    }
    let here = frame.handle();
    if let Some(reason) = availability::reason(workspace, id, here.clone()) {
        frame.toast(Tone::Info, reason);
        return;
    }
    if frame.is_detached() {
        if id == "kirin.close-window" {
            crate::workspace::detached::close(frame);
            return;
        }
        if FORWARDED.contains(&id) {
            if let Some(handle) = workspace.frame.handle() {
                handle.focus();
            }
            run(workspace.frame, id);
            return;
        }
    }
    if let Err(reason) = app.commands.run(id, &workspace.invocation(here)) {
        frame.toast(Tone::Info, reason);
    }
}
