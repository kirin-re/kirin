//! Decides whether a command can run in a window right now, what it is called there, and whether it
//! applies at all. Menus, the palette, keys and buttons all ask here, so they always agree.
//!
//! The capabilities that `kirin_app::commands::builtins` declares, such as needing a program or a
//! decoded function, are checked here in the same way for every command. Conditions that only one
//! command knows about, such as whether there is control flow at the cursor, come from the state
//! that its handler registered.
//!
//! Every function here is tracked, so an open menu updates as the program changes.

use std::sync::OnceLock;

use crate::state::App;
use kirin_app::commands::Registry;
use zgui::prelude::*;

use crate::workspace::frame::Workspace;

/// Returns the built-in command table, read once.
pub fn registry() -> &'static Registry {
    static REGISTRY: OnceLock<Registry> = OnceLock::new();
    REGISTRY.get_or_init(kirin_app::commands::builtins)
}

/// Commands that close views. Before their handlers run, Kirin checks that no decompiler holds an
/// unsaved edit.
pub const DISCARDING: &[&str] = &["kirin.quit", "kirin.reset-layout", "kirin.restore-layout"];

/// Returns the name of `id` as it should appear in `workspace` right now.
///
/// Undo and Redo include the name of the edit they would act on.
pub fn label(workspace: Workspace, id: &str) -> String {
    if matches!(id, "kirin.undo-knowledge" | "kirin.redo-knowledge")
        && let Some(image) = workspace.active_image()
        && let Some(document) = App::get().hub.knowledge(&image)
    {
        let (verb, label) = if id == "kirin.undo-knowledge" {
            ("Undo", document.undo_label())
        } else {
            ("Redo", document.redo_label())
        };
        if let Some(label) = label {
            return format!("{verb} {label}");
        }
    }
    registry()
        .commands
        .get(id)
        .map_or_else(|| id.to_owned(), |c| c.label.clone())
}

/// Returns true if `id` applies to the active program at all.
///
/// Menus and the palette hide commands that do not apply instead of greying them out. For example,
/// the ARM and Thumb commands do not apply to an x86 program.
pub fn applies(workspace: Workspace, id: &str) -> bool {
    if matches!(id, "kirin.disassemble-arm" | "kirin.disassemble-thumb") {
        return workspace.active_context().is_some_and(|context| {
            context
                .program
                .raw_image
                .as_ref()
                .is_some_and(|raw| raw.isa.is_some())
        });
    }
    true
}

/// Returns the reason `id` cannot run in `workspace` right now, or `None` if it can.
pub fn reason(workspace: Workspace, id: &str, here: Option<WindowHandle>) -> Option<String> {
    let app = App::get();
    if let Some(reason) = capability_reason(workspace, id) {
        return Some(reason);
    }
    if !app.commands.exists(id) {
        return Some("Not available in this build yet".into());
    }
    app.commands
        .state(id, &workspace.invocation(here))
        .enabled
        .err()
}

/// Returns whether toggle command `id` is on. Returns `None` for commands that are not toggles.
pub fn checked(workspace: Workspace, id: &str, here: Option<WindowHandle>) -> Option<bool> {
    let app = App::get();
    if !app.commands.exists(id) {
        return None;
    }
    app.commands.state(id, &workspace.invocation(here)).checked
}

/// Returns true while the active program is being analyzed, which the Analyze command shows.
fn analyzing(workspace: Workspace) -> bool {
    let app = App::get();
    app.commands.exists("kirin.analyze")
        && app
            .commands
            .state("kirin.analyze", &workspace.invocation(None))
            .enabled
            .as_ref()
            .is_err_and(|reason| reason == "The program is being analyzed")
}

fn capability_reason(workspace: Workspace, id: &str) -> Option<String> {
    let command = registry().commands.get(id)?;
    for capability in &command.required_capabilities {
        let reason = match capability.as_str() {
            "program" if workspace.active_context().is_none() => Some("Open a program first"),
            // The welcome screen stands in for the dock: there is no layout to change until a
            // program is open.
            "layout" | "movable-panel" | "previous-layout" if !workspace.has_views() => {
                Some("Open a program first")
            }
            "movable-panel"
                if crate::workspace::panel_movement::movable_panel_count(workspace) == 0 =>
            {
                Some("Open a panel first")
            }
            "analysis" if !workspace.opening.running() && !analyzing(workspace) => {
                Some("Nothing is being imported or analyzed")
            }
            "previous-layout" if workspace.previous.with(Option::is_none) => {
                Some("No previous layout to restore")
            }
            "knowledge" | "undo-knowledge" | "redo-knowledge" => {
                return knowledge_reason(workspace, id, capability);
            }
            "program" | "layout" | "analysis" | "previous-layout" | "movable-panel" => None,
            _ => Some("Required capability is unavailable"),
        };
        if let Some(reason) = reason {
            return Some(reason.into());
        }
    }
    None
}

fn knowledge_reason(workspace: Workspace, id: &str, capability: &str) -> Option<String> {
    let context = match workspace.active_context() {
        Some(context) => context,
        None => return Some("Open a program first".into()),
    };
    if id == "kirin.edit-function-comment"
        && context.program.function_at(context.address()).is_none()
    {
        return Some("Select a location inside a known function".into());
    }
    let image = &context.program.image;
    if let Some(reason) = crate::project::knowledge::edit_blocker(image) {
        return Some(reason);
    }
    let document = App::get().hub.knowledge(image)?;
    if capability == "undo-knowledge" && document.undo_label().is_none() {
        Some("No project edit to undo".into())
    } else if capability == "redo-knowledge" && document.redo_label().is_none() {
        Some("No project edit to redo".into())
    } else {
        None
    }
}
