//! Commands that program views implement.
//!
//! These are the navigation jumps, Back and Forward, Follow target, the graph toggle and opening
//! another view of the same program. Each command acts on the active program view of the window it
//! ran in.

use crate::state::App;
use crate::state::commands::{CommandState, Invocation};
use kirin_app::commands::{self, Command};
use kirin_app::navigation::Presentation;
use kirin_app::program_view::Jump;
use zgui::prelude::*;

use super::model;
use crate::panels::program::model::ProgramModel;

const NO_PROGRAM: &str = "Open a program first";

/// Returns the active program view of the window that ran the command.
pub fn active(app: App, invocation: &Invocation) -> Option<ProgramModel> {
    let id = app
        .hub
        .sources
        .with(|s| s.last_active.get(&invocation.window).copied())?;
    model(app, id)
}

fn register_view(
    app: App,
    command: &Command,
    run: impl Fn(ProgramModel, &Invocation) + 'static,
    state: impl Fn(ProgramModel) -> Result<(), String> + 'static,
) {
    app.commands.register_with_state(
        command,
        move |invocation| {
            if let Some(model) = active(app, invocation) {
                run(model, invocation);
                model.focus();
            }
        },
        move |invocation| match active(app, invocation) {
            Some(model) => CommandState::from_result(state(model)),
            None => CommandState::disabled(NO_PROGRAM),
        },
    );
}

pub(super) fn register(app: App) {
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
            app,
            command,
            move |model, _| model.jump(jump),
            move |model| {
                model
                    .view
                    .with(|v| v.destination(jump).map(drop).map_err(str::to_owned))
            },
        );
    }
    register_view(
        app,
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
                    Err("No mapped reference destination".to_owned())
                }
            })
        },
    );
    for (command, back) in [(&commands::BACK, true), (&commands::FORWARD, false)] {
        register_view(
            app,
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
                    Err("No location in this direction".to_owned())
                }
            },
        );
    }
    app.commands.register_with_state(
        &commands::TOGGLE_GRAPH,
        move |invocation| {
            if let Some(model) = active(app, invocation) {
                let mode = match model.presentation.get_untracked() {
                    Presentation::Graph => Presentation::Linear,
                    _ => Presentation::Graph,
                };
                model.change_presentation(mode);
                model.focus();
            }
        },
        move |invocation| {
            let Some(model) = active(app, invocation) else {
                return CommandState::disabled(NO_PROGRAM);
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
                CommandState::disabled("No decoded control flow at this location")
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
                super::duplicate(app, invocation.window, source);
            }
        },
        move |invocation| match active(app, invocation) {
            Some(_) => CommandState::READY,
            None => CommandState::disabled(NO_PROGRAM),
        },
    );
}
