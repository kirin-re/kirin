//! Knowledge and settings commands.
//!
//! Kirin registers the handlers of the commands that edit knowledge and of the commands that open
//! Preferences, the shortcut editor, and About.
//!
//! Each command acts on the active program view of the window in which it ran. A command that
//! cannot run is greyed out and states its reason.

use crate::state::App;
use crate::state::commands::{CommandState, Invocation};
use kirin_app::commands::{self, Command};
use kirin_app::context::ProgramContext;
use kirin_app::knowledge::{Classification, Property};
use kirin_core::data::{DataType, Encoding};
use zgui::prelude::*;

use crate::forms::{annotation, classify, function, knowledge};
use crate::windows::{about, preferences};

// Returns a handler that runs `run` on the context of the active program view.
fn on_context(
    run: impl Fn(ProgramContext, Option<WindowId>) + 'static,
) -> impl Fn(&Invocation) + 'static {
    let app = App::get();
    move |invocation| {
        if let Some(context) = app.hub.active_context(invocation.window) {
            run(context, invocation.here.as_ref().map(WindowHandle::id));
        }
    }
}

/// Registers `command` to run `run` on the context of the active program view.
fn knowledge_command(command: &Command, run: impl Fn(ProgramContext, Option<WindowId>) + 'static) {
    let app = App::get();
    app.commands.register(command, on_context(run));
}

/// Applies `kind` to the selection of the active view.
fn classify(context: ProgramContext, kind: Option<Classification>, at: Option<WindowId>) {
    let source = knowledge::source(&context);
    classify::apply_to_selection(context, kind, source, at);
}

/// Registers the handler of each command in this module.
///
/// Called once at startup.
pub fn register() {
    let app = App::get();
    app.commands
        .register(&commands::PREFERENCES, move |_| preferences::open());
    app.commands
        .register(&commands::SHORTCUTS, move |_| preferences::open_shortcuts());
    app.commands
        .register(&commands::ABOUT, move |_| about::open());

    knowledge_command(&commands::EDIT_NAME, |context, _| {
        annotation::edit(context, Property::Name)
    });
    knowledge_command(&commands::EDIT_COMMENT, |context, _| {
        annotation::edit(context, Property::Comment)
    });
    knowledge_command(&commands::EDIT_FUNCTION_COMMENT, |context, _| {
        annotation::function_comment(context)
    });

    knowledge_command(&commands::DEFINE_DATA, |context, _| {
        classify::change_type(context, None)
    });
    knowledge_command(&commands::DEFINE_ARRAY, |context, _| {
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
        knowledge_command(command, move |context, at| {
            let kind = kirin_app::classification::cycled_integer(
                &context.program,
                context.address(),
                forward,
            );
            classify(context, Some(Classification::Data(kind)), at);
        });
    }
    knowledge_command(&commands::DEFINE_STRING, |context, at| {
        let kind = DataType::String(Encoding::Ascii);
        classify(context, Some(Classification::Data(kind)), at);
    });
    app.commands.register_with_state(
        &commands::DISASSEMBLE,
        on_context(|context, at| classify(context, Some(Classification::Code), at)),
        move |invocation| match app.hub.active_context(invocation.window) {
            Some(context) if knowledge::source(&context).is_some() => CommandState::READY,
            _ => CommandState::disabled("Disassembly requires an open source binary"),
        },
    );
    knowledge_command(&commands::UNDEFINE, |context, at| {
        classify(context, Some(Classification::Undefined), at)
    });
    knowledge_command(&commands::RESTORE_CLASSIFICATION, |context, at| {
        classify(context, None, at)
    });
    for (command, isa) in [
        (&commands::DISASSEMBLE_ARM, "arm"),
        (&commands::DISASSEMBLE_THUMB, "thumb"),
    ] {
        knowledge_command(command, move |context, at| {
            if let Some(document) = crate::project::knowledge::document(&context.program.image) {
                classify::seed(context, document, Some(isa.to_owned()), at);
            }
        });
    }

    knowledge_command(&commands::CREATE_FUNCTION, |context, at| {
        let source = knowledge::source(&context);
        function::create(context, source, at);
    });
    knowledge_command(&commands::EDIT_FUNCTION, |context, at| {
        let source = knowledge::source(&context);
        function::edit(context, source, None, at);
    });
    knowledge_command(&commands::DELETE_FUNCTION, |context, at| {
        function::delete(context, at)
    });
}
