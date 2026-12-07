//! Handlers for the commands that edit knowledge.
//!
//! Each command acts on the active program view of the window it ran in. When a command cannot run,
//! it is greyed out with the reason.

use crate::state::App;
use crate::state::commands::{CommandState, Invocation};
use kirin_app::context::ProgramContext;
use kirin_app::knowledge::Classification;
use kirin_core::data::{DataType, Encoding};
use zgui::prelude::*;

use crate::forms::{annotation, classify, function, knowledge};
use crate::windows::{about, preferences};

/// Returns the program context that a knowledge command runs on, or the reason it cannot run right
/// now.
fn knowledge_reason(app: App, invocation: &Invocation, id: &str) -> Result<ProgramContext, String> {
    let context = app
        .hub
        .active_context(invocation.window)
        .ok_or("Open a program first")?;
    if id == "kirin.edit-function-comment"
        && context.program.function_at(context.address()).is_none()
    {
        return Err("Select a location inside a known function".into());
    }
    match crate::project::knowledge::edit_blocker(&context.program.image) {
        Some(reason) => Err(reason),
        None => Ok(context),
    }
}

/// Returns the state of knowledge command `id`, after the checks particular to some commands.
fn state(app: App, invocation: &Invocation, id: &'static str) -> CommandState {
    let context = app.hub.active_context(invocation.window);
    let particular = match id {
        "kirin.disassemble" => match &context {
            Some(context) if knowledge::source(app, context).is_some() => Ok(()),
            _ => Err("Disassembly requires an open source binary".to_owned()),
        },
        "kirin.disassemble-arm" | "kirin.disassemble-thumb" => match &context {
            None => Err("Open a program first".to_owned()),
            Some(context) if !arm_raw(context) => {
                Err("Only ARM raw images choose an instruction set".to_owned())
            }
            Some(_) => Ok(()),
        },
        _ => Ok(()),
    };
    CommandState::from_result(
        particular.and_then(|()| knowledge_reason(app, invocation, id).map(drop)),
    )
}

/// Returns true if the program is an ARM raw image, whose functions have an instruction set.
fn arm_raw(context: &ProgramContext) -> bool {
    context
        .program
        .raw_image
        .as_ref()
        .is_some_and(|raw| raw.isa.is_some())
}

/// Registers `id` as a knowledge command running `run` on the active program view's context.
fn knowledge_command(
    app: App,
    id: &'static str,
    run: impl Fn(App, ProgramContext, Option<WindowId>) + 'static,
) {
    app.commands.register_with_state(
        id,
        move |invocation| {
            let context = app.hub.contexts.with_untracked(|contexts| {
                let panel = app
                    .hub
                    .sources
                    .with_untracked(|s| s.last_active.get(&invocation.window).copied())?;
                contexts.get(&panel).cloned()
            });
            if let Some(context) = context {
                run(app, context, invocation.here.as_ref().map(WindowHandle::id));
            }
        },
        move |invocation| state(app, invocation, id),
    );
}

/// Applies `kind` to the active view's selection.
fn classify(app: App, context: ProgramContext, kind: Option<Classification>, at: Option<WindowId>) {
    let source = knowledge::source(app, &context);
    classify::apply_to_selection(app, context, kind, source, at);
}

pub(crate) fn register(app: App) {
    app.commands
        .register("kirin.preferences", move |_| preferences::open(app));
    app.commands
        .register("kirin.shortcuts", move |_| preferences::open_shortcuts(app));
    app.commands
        .register("kirin.about", move |_| about::open(app));

    knowledge_command(app, "kirin.edit-name", |app, context, _| {
        annotation::rename(app, context)
    });
    knowledge_command(app, "kirin.edit-comment", |app, context, _| {
        annotation::comment(app, context)
    });
    knowledge_command(app, "kirin.edit-function-comment", |app, context, _| {
        annotation::function_comment(app, context)
    });

    knowledge_command(app, "kirin.define-data", |_, context, _| {
        classify::change_type(context, None)
    });
    knowledge_command(app, "kirin.define-array", |_, context, _| {
        let initial = kirin_app::classification::suggested_array(
            &context.program,
            context.address(),
            context.selection.byte_len(),
        );
        classify::change_type(context, Some(initial));
    });
    for (id, forward) in [
        ("kirin.define-cycle", true),
        ("kirin.define-cycle-back", false),
    ] {
        knowledge_command(app, id, move |app, context, at| {
            let kind = kirin_app::classification::cycled_integer(
                &context.program,
                context.address(),
                forward,
            );
            classify(app, context, Some(Classification::Data(kind)), at);
        });
    }
    knowledge_command(app, "kirin.define-string", |app, context, at| {
        let kind = DataType::String(Encoding::Ascii);
        classify(app, context, Some(Classification::Data(kind)), at);
    });
    knowledge_command(app, "kirin.disassemble", |app, context, at| {
        classify(app, context, Some(Classification::Code), at)
    });
    knowledge_command(app, "kirin.undefine", |app, context, at| {
        classify(app, context, Some(Classification::Undefined), at)
    });
    knowledge_command(app, "kirin.restore-classification", |app, context, at| {
        classify(app, context, None, at)
    });
    for (id, isa) in [
        ("kirin.disassemble-arm", "arm"),
        ("kirin.disassemble-thumb", "thumb"),
    ] {
        knowledge_command(app, id, move |app, context, at| {
            if let Some(document) = crate::project::knowledge::document(&context.program.image) {
                classify::seed(app, context, document, Some(isa.to_owned()), at);
            }
        });
    }

    knowledge_command(app, "kirin.create-function", |app, context, at| {
        let source = knowledge::source(app, &context);
        function::create(app, context, source, at);
    });
    knowledge_command(app, "kirin.edit-function", |app, context, at| {
        let source = knowledge::source(app, &context);
        function::edit(app, context, source, None, at);
    });
    knowledge_command(app, "kirin.delete-function", |app, context, at| {
        function::delete(app, context, at)
    });
}
