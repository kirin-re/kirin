//! Commands that act on a program view.
//!
//! They are the navigation jumps, Back and Forward, Follow target, the graph toggle, and opening
//! another view of the same program. Each command acts on the active program view of the window in
//! which it ran.

use crate::state::App;
use crate::state::commands::{CommandState, Invocation};
use kirin_app::commands::{self, Command};
use kirin_app::navigation::Presentation;
use kirin_app::program_view::Jump;
use zgui::prelude::*;

use super::model;
use crate::panels::program::model::ProgramModel;

/// Returns the active program view of the window that ran the command.
pub fn active(invocation: &Invocation) -> Option<ProgramModel> {
    let app = App::get();
    let id = app
        .hub
        .sources
        .with(|s| s.last_active.get(&invocation.window).copied())?;
    model(id)
}

fn register_view(
    command: &Command,
    run: impl Fn(ProgramModel, &Invocation) + 'static,
    state: impl Fn(ProgramModel) -> Result<(), String> + 'static,
) {
    let app = App::get();
    app.commands.register_with_state(
        command,
        move |invocation| {
            if let Some(model) = active(invocation) {
                run(model, invocation);
                model.focus();
            }
        },
        move |invocation| match active(invocation) {
            Some(model) => CommandState::from_result(state(model)),
            None => CommandState::disabled(tr!("open-program-first")),
        },
    );
}

pub(super) fn register() {
    let app = App::get();
    for (command, jump) in [
        (&commands::FUNCTION_START, Jump::FunctionStart),
        (&commands::NEXT_FUNCTION, Jump::NextFunction),
        (&commands::PREVIOUS_FUNCTION, Jump::PreviousFunction),
        (&commands::NEXT_BLOCK, Jump::NextBlock),
        (&commands::PREVIOUS_BLOCK, Jump::PreviousBlock),
        (&commands::NEXT_UNCLASSIFIED, Jump::NextUnclassified),
        (&commands::NEXT_DATA, Jump::NextData),
        (&commands::NEXT_CODE, Jump::NextCode),
    ] {
        register_view(
            command,
            move |model, _| model.jump(jump),
            move |model| model.view.with(|v| v.destination(jump).map(drop)),
        );
    }
    register_view(
        &commands::FOLLOW_TARGET,
        |model, _| model.follow_at(model.selected_address()),
        |model| {
            model.view.with(|v| {
                let mapped = v
                    .references
                    .targets(&v.program, v.selected_address())
                    .iter()
                    .any(|r| {
                        v.program
                            .regions
                            .iter()
                            .any(|region| region.contains(r.target))
                    });
                if mapped {
                    Ok(())
                } else {
                    Err(tr!("listing-no-mapped-target"))
                }
            })
        },
    );
    for (command, back) in [(&commands::BACK, true), (&commands::FORWARD, false)] {
        register_view(
            command,
            move |model, _| model.history(back),
            move |model| {
                let available = model.view.with(|v| {
                    if back {
                        v.navigation.can_go_back()
                    } else {
                        v.navigation.can_go_forward()
                    }
                });
                if available {
                    Ok(())
                } else {
                    Err(tr!("listing-no-more-locations"))
                }
            },
        );
    }
    app.commands.register_with_state(
        &commands::TOGGLE_GRAPH,
        move |invocation| {
            if let Some(model) = active(invocation) {
                let mode = match model.presentation.get_untracked() {
                    Presentation::Graph => Presentation::Linear,
                    _ => Presentation::Graph,
                };
                model.change_presentation(mode);
                model.focus();
            }
        },
        move |invocation| {
            let Some(model) = active(invocation) else {
                return CommandState::disabled(tr!("open-program-first"));
            };
            let graph = model.presentation.get() == Presentation::Graph;
            let available = graph
                || model.view.with(|v| {
                    v.program
                        .function_at(v.selected_address())
                        .is_some_and(|f| !f.blocks.is_empty())
                });
            let state = if available {
                CommandState::READY
            } else {
                CommandState::disabled(tr!("listing-no-control-flow"))
            };
            state.checked(graph)
        },
    );
    app.commands.register_with_state(
        &commands::PROGRAM_VIEW,
        move |invocation| {
            let source = app
                .hub
                .sources
                .with_untracked(|s| s.last_active.get(&invocation.window).copied());
            if let Some(source) = source {
                super::duplicate(invocation.window, source);
            }
        },
        move |invocation| match active(invocation) {
            Some(_) => CommandState::READY,
            None => CommandState::disabled(tr!("open-program-first")),
        },
    );
}
