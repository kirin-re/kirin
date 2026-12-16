//! Whether a command applies, can run now, and what it is called.
//!
//! Menus, the palette, keys, and buttons all call into this module so that they agree with one
//! another.
//!
//! The requirements that `kirin_app::commands` declares (e.g. needing a program or an editable
//! project) are checked here for every command in the same way. A condition that only one
//! command needs (e.g. whether there is control flow at the cursor) comes from the state
//! that the handler of the command registered.
//!
//! Every function here is tracked, so an open menu updates as the program changes.

use crate::state::App;
use kirin_app::commands::{self, Command, Requirement};
use kirin_app::extensions::{InvocationSource, Subject};
use zgui::prelude::*;

use crate::workspace::frame::Workspace;

/// Returns the name of `id` as it should appear in `workspace` right now.
///
/// Undo and Redo include the name of the edit they would act on.
pub fn label(workspace: Workspace, id: &str) -> String {
    let undo = id == commands::UNDO_KNOWLEDGE.id;
    if (undo || id == commands::REDO_KNOWLEDGE.id)
        && let Some(image) = workspace.active_image()
        && let Some(document) = App::get().hub.knowledge(&image)
    {
        let text = if undo {
            document
                .undo_label()
                .map(|action| tr!("undo-action", action = action))
        } else {
            document
                .redo_label()
                .map(|action| tr!("redo-action", action = action))
        };
        if let Some(text) = text {
            return text;
        }
    }
    App::get()
        .commands
        .command(id)
        .map_or_else(|| id.to_owned(), |c| c.label())
}

/// Returns `true` if `id` applies to the active program at all.
///
/// Menus and palette hide commands that do not apply instead of disabling them. The ARM and
/// Thumb commands, for example, do not apply to an x86 program.
pub fn applies(workspace: Workspace, id: &str) -> bool {
    applies_for(workspace, id, None)
}

/// Returns `true` if `id` applies to `workspace` and `subject`.
pub fn applies_for(workspace: Workspace, id: &str, subject: Option<&Subject>) -> bool {
    let Some(command) = App::get().commands.command(id) else {
        return false;
    };
    command.requires.iter().all(|&requirement| {
        !command.hidden_unless(requirement) || unmet(workspace, requirement, subject).is_none()
    })
}

/// Returns the reason why `id` cannot run in `workspace` right now, or `None` if it can.
///
/// An unknown `id` also produces a reason.
pub fn reason(workspace: Workspace, id: &str, here: Option<WindowHandle>) -> Option<String> {
    reason_for(workspace, id, here, None, InvocationSource::MainMenu)
}

/// Returns the reason why `id` cannot run in `workspace` for `subject`, or `None` if it can.
pub fn reason_for(
    workspace: Workspace,
    id: &str,
    here: Option<WindowHandle>,
    subject: Option<&Subject>,
    source: InvocationSource,
) -> Option<String> {
    let app = App::get();
    let Some(Command { requires, .. }) = app.commands.command(id) else {
        return Some(tr!("workspace-unknown-command", id = id));
    };
    if let Some(reason) = requires
        .iter()
        .find_map(|&requirement| unmet(workspace, requirement, subject))
    {
        return Some(reason);
    }
    app.commands
        .state(
            id,
            &workspace.invocation_with(here, subject.cloned(), source),
        )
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
fn unmet(
    workspace: Workspace,
    requirement: Requirement,
    subject: Option<&Subject>,
) -> Option<String> {
    let reason = match requirement {
        Requirement::Program if workspace.active_context().is_none() => {
            tr!("open-program-first")
        }
        // The welcome screen replaces the dock, so there is no layout to change until a program is
        // open.
        Requirement::Views | Requirement::MovablePanel | Requirement::PreviousLayout
            if !workspace.has_views() =>
        {
            tr!("open-program-first")
        }
        Requirement::MovablePanel if workspace.dock().panels().is_empty() => {
            tr!("workspace-open-panel-first")
        }
        Requirement::PreviousLayout if workspace.previous.with(Option::is_none) => {
            tr!("workspace-no-previous-layout")
        }
        Requirement::ImportOrAnalysis if !workspace.opening.running() && !analyzing(workspace) => {
            tr!("workspace-nothing-running")
        }
        Requirement::Knowledge
        | Requirement::Undo
        | Requirement::Redo
        | Requirement::InFunction
        | Requirement::Selection
        | Requirement::ArmRawImage => return program_unmet(workspace, requirement, subject),
        _ => return None,
    };
    Some(reason)
}

// Returns the reason why a requirement about the active program does not hold in `workspace`.
fn program_unmet(
    workspace: Workspace,
    requirement: Requirement,
    subject: Option<&Subject>,
) -> Option<String> {
    let Some(context) = workspace.active_context() else {
        return Some(tr!("open-program-first"));
    };
    let image = &context.program.image;
    let reason = match requirement {
        Requirement::Knowledge => return crate::project::knowledge::edit_blocker(image),
        Requirement::InFunction => {
            let address = match subject {
                Some(Subject::Address(address)) => Some(*address),
                Some(Subject::Selection(ranges)) => ranges.first().map(|r| r.start),
                Some(Subject::DecompilerToken(token)) => Some(token.function),
                Some(Subject::None) => None,
                None => Some(context.address()),
            };
            if address.is_none_or(|addr| context.program.function_at(addr).is_none()) {
                tr!("not-in-function")
            } else {
                return None;
            }
        }
        Requirement::Selection => {
            let has_selection = match subject {
                Some(Subject::Selection(ranges)) => !ranges.is_empty(),
                Some(_) => false,
                None => context
                    .selection
                    .byte_ranges()
                    .is_some_and(|r| !r.is_empty()),
            };
            if !has_selection {
                tr!("select-bytes-first")
            } else {
                return None;
            }
        }
        Requirement::ArmRawImage
            if !context
                .program
                .raw_image
                .as_ref()
                .is_some_and(|raw| raw.isa.is_some()) =>
        {
            tr!("workspace-instruction-set-arm-raw-only")
        }
        Requirement::Undo | Requirement::Redo => {
            let document = App::get().hub.knowledge(image)?;
            if requirement == Requirement::Undo && document.undo_label().is_none() {
                tr!("project-error-nothing-to-undo")
            } else if requirement == Requirement::Redo && document.redo_label().is_none() {
                tr!("project-error-nothing-to-redo")
            } else {
                return None;
            }
        }
        _ => return None,
    };
    Some(reason)
}

// Returns `true` while the active program is being analyzed.
fn analyzing(workspace: Workspace) -> bool {
    workspace
        .active_context()
        .is_some_and(|context| crate::analysis::runs::running(&context.program.image))
}
