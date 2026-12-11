//! Handlers for the commands that edit knowledge.
//!
//! Each command acts on the active program view of the window it ran in. When a command cannot run,
//! it is greyed out with the reason.

use crate::state::App;
use crate::state::commands::{CommandState, Invocation};
use kirin_app::commands::{self, Command};
use kirin_app::context::ProgramContext;
use kirin_app::knowledge::Classification;
use kirin_core::data::{DataType, Encoding};
use zgui::prelude::*;

use crate::forms::{annotation, classify, function, knowledge};
use crate::windows::{about, preferences};

// Returns a handler that runs `run` on the context of the active program view.
fn on_context(
    app: App,
    run: impl Fn(App, ProgramContext, Option<WindowId>) + 'static,
) -> impl Fn(&Invocation) + 'static {
    move |invocation| {
        if let Some(context) = app.hub.active_context(invocation.window) {
            run(app, context, invocation.here.as_ref().map(WindowHandle::id));
        }
    }
}

/// Registers `command`, which runs `run` on the context of the active program view.
fn knowledge_command(
    app: App,
    command: &Command,
    run: impl Fn(App, ProgramContext, Option<WindowId>) + 'static,
) {
    app.commands.register(command, on_context(app, run));
}

/// Applies `kind` to the active view's selection.
fn classify(app: App, context: ProgramContext, kind: Option<Classification>, at: Option<WindowId>) {
    let source = knowledge::source(app, &context);
    classify::apply_to_selection(app, context, kind, source, at);
}

pub(crate) fn register(app: App) {
    app.commands
        .register(&commands::PREFERENCES, move |_| preferences::open(app));
    app.commands.register(&commands::SHORTCUTS, move |_| {
        preferences::open_shortcuts(app)
    });
    app.commands
        .register(&commands::ABOUT, move |_| about::open(app));

    knowledge_command(app, &commands::EDIT_NAME, |app, context, _| {
        annotation::rename(app, context)
    });
    knowledge_command(app, &commands::EDIT_COMMENT, |app, context, _| {
        annotation::comment(app, context)
    });
    knowledge_command(app, &commands::EDIT_FUNCTION_COMMENT, |app, context, _| {
        annotation::function_comment(app, context)
    });

    knowledge_command(app, &commands::DEFINE_DATA, |_, context, _| {
        classify::change_type(context, None)
    });
    knowledge_command(app, &commands::DEFINE_ARRAY, |_, context, _| {
        let initial = kirin_app::classification::suggested_array(
            &context.program,
            context.address(),
            context.selection.byte_len(),
        );
        classify::change_type(context, Some(initial));
    });
    for (command, forward) in [
        (&commands::DEFINE_CYCLE, true),
        (&commands::DEFINE_CYCLE_BACK, false),
    ] {
        knowledge_command(app, command, move |app, context, at| {
            let kind = kirin_app::classification::cycled_integer(
                &context.program,
                context.address(),
                forward,
            );
            classify(app, context, Some(Classification::Data(kind)), at);
        });
    }
    knowledge_command(app, &commands::DEFINE_STRING, |app, context, at| {
        let kind = DataType::String(Encoding::Ascii);
        classify(app, context, Some(Classification::Data(kind)), at);
    });
    app.commands.register_with_state(
        &commands::DISASSEMBLE,
        on_context(app, |app, context, at| {
            classify(app, context, Some(Classification::Code), at)
        }),
        move |invocation| match app.hub.active_context(invocation.window) {
            Some(context) if knowledge::source(app, &context).is_some() => CommandState::READY,
            _ => CommandState::disabled("Disassembly requires an open source binary"),
        },
    );
    knowledge_command(app, &commands::UNDEFINE, |app, context, at| {
        classify(app, context, Some(Classification::Undefined), at)
    });
    knowledge_command(
        app,
        &commands::RESTORE_CLASSIFICATION,
        |app, context, at| classify(app, context, None, at),
    );
    for (command, isa) in [
        (&commands::DISASSEMBLE_ARM, "arm"),
        (&commands::DISASSEMBLE_THUMB, "thumb"),
    ] {
        knowledge_command(app, command, move |app, context, at| {
            if let Some(document) = crate::project::knowledge::document(&context.program.image) {
                classify::seed(app, context, document, Some(isa.to_owned()), at);
            }
        });
    }

    knowledge_command(app, &commands::CREATE_FUNCTION, |app, context, at| {
        let source = knowledge::source(app, &context);
        function::create(app, context, source, at);
    });
    knowledge_command(app, &commands::EDIT_FUNCTION, |app, context, at| {
        let source = knowledge::source(app, &context);
        function::edit(app, context, source, None, at);
    });
    knowledge_command(app, &commands::DELETE_FUNCTION, |app, context, at| {
        function::delete(app, context, at)
    });
}
