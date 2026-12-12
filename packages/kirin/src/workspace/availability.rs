//! Whether a command applies, can run now, and what it is called.
//!
//! Kirin decides here whether a command applies at all, whether it can run in a window right now,
//! and what it is called there. Menus, the palette, keys, and buttons all call into this module so
//! that they agree with one another.
//!
//! The requirements that `kirin_app::commands` declares (e.g. needing a program or an editable
//! project) are checked here for every command in the same way. A condition that only one
//! command needs (e.g. whether there is control flow at the cursor) comes from the state
//! that the handler of the command registered.
//!
//! Every function here is tracked, so an open menu updates as the program changes.

use crate::state::App;
use kirin_app::commands::{self, Command, Requirement};
use zgui::prelude::*;

use crate::workspace::frame::Workspace;

/// Returns the name of `id` as it should appear in `workspace` right now.
///
/// Undo and Redo include the name of the edit on which they would act.
pub fn label(workspace: Workspace, id: &str) -> String {
    let undo = id == commands::UNDO_KNOWLEDGE.id;
    if (undo || id == commands::REDO_KNOWLEDGE.id)
        && let Some(image) = workspace.active_image()
        && let Some(document) = App::get().hub.knowledge(&image)
    {
        let (verb, label) = if undo {
            ("Undo", document.undo_label())
        } else {
            ("Redo", document.redo_label())
        };
        if let Some(label) = label {
            return format!("{verb} {label}");
        }
    }
    App::get()
        .commands
        .command(id)
        .map_or_else(|| id.to_owned(), |c| c.label.into_owned())
}

/// Returns `true` if `id` applies to the active program at all.
///
/// Menus and palette hide commands that do not apply instead of disabling them. The ARM and
/// Thumb commands, for example, do not apply to an x86 program.
pub fn applies(workspace: Workspace, id: &str) -> bool {
    let Some(command) = App::get().commands.command(id) else {
        return false;
    };
    command.requires.iter().all(|&requirement| {
        !command.hidden_unless(requirement) || unmet(workspace, requirement).is_none()
    })
}

/// Returns the reason why `id` cannot run in `workspace` right now, or `None` if it can.
///
/// An unknown `id` also produces a reason.
pub fn reason(workspace: Workspace, id: &str, here: Option<WindowHandle>) -> Option<String> {
    let app = App::get();
    let Some(Command { requires, .. }) = app.commands.command(id) else {
        return Some(format!("Unknown command {id}"));
    };
    if let Some(reason) = requires
        .iter()
        .find_map(|&requirement| unmet(workspace, requirement))
    {
        return Some(reason);
    }
    app.commands
        .state(id, &workspace.invocation(here))
        .enabled
        .err()
}

/// Returns whether toggle command `id` is on, or `None` if `id` is not a toggle.
pub fn checked(workspace: Workspace, id: &str, here: Option<WindowHandle>) -> Option<bool> {
    App::get()
        .commands
        .state(id, &workspace.invocation(here))
        .checked
}

// Returns the reason why `requirement` does not hold in `workspace`, or `None` if it holds.
fn unmet(workspace: Workspace, requirement: Requirement) -> Option<String> {
    const NO_PROGRAM: &str = "Open a program first";
    let reason = match requirement {
        Requirement::Program if workspace.active_context().is_none() => NO_PROGRAM,
        // The welcome screen replaces the dock, so there is no layout to change until a program is
        // open.
        Requirement::Views | Requirement::MovablePanel | Requirement::PreviousLayout
            if !workspace.has_views() =>
        {
            NO_PROGRAM
        }
        Requirement::MovablePanel if workspace.dock().panels().is_empty() => "Open a panel first",
        Requirement::PreviousLayout if workspace.previous.with(Option::is_none) => {
            "No previous layout to restore"
        }
        Requirement::ImportOrAnalysis if !workspace.opening.running() && !analyzing(workspace) => {
            "Nothing is being imported or analyzed"
        }
        Requirement::Knowledge
        | Requirement::Undo
        | Requirement::Redo
        | Requirement::InFunction
        | Requirement::ArmRawImage => return program_unmet(workspace, requirement),
        _ => return None,
    };
    Some(reason.into())
}

// Returns the reason why a requirement about the active program does not hold in `workspace`.
fn program_unmet(workspace: Workspace, requirement: Requirement) -> Option<String> {
    let Some(context) = workspace.active_context() else {
        return Some("Open a program first".into());
    };
    let image = &context.program.image;
    let reason = match requirement {
        Requirement::Knowledge => return crate::project::knowledge::edit_blocker(image),
        Requirement::InFunction if context.program.function_at(context.address()).is_none() => {
            "Select a location inside a known function"
        }
        Requirement::ArmRawImage
            if !context
                .program
                .raw_image
                .as_ref()
                .is_some_and(|raw| raw.isa.is_some()) =>
        {
            "Only ARM raw images choose an instruction set"
        }
        Requirement::Undo | Requirement::Redo => {
            let document = App::get().hub.knowledge(image)?;
            if requirement == Requirement::Undo && document.undo_label().is_none() {
                "No project edit to undo"
            } else if requirement == Requirement::Redo && document.redo_label().is_none() {
                "No project edit to redo"
            } else {
                return None;
            }
        }
        _ => return None,
    };
    Some(reason.into())
}

// Returns `true` while the active program is being analyzed.
fn analyzing(workspace: Workspace) -> bool {
    workspace
        .active_context()
        .is_some_and(|context| crate::analysis::runs::running(&context.program.image))
}
