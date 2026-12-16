//! Command handlers for knowledge edits, import/analysis dialogs, Preferences, Shortcuts, and About.
//!
//! Each command acts on the active program view of the window where it ran. A command that
//! cannot run is greyed out and states its reason.

use crate::state::App;
use crate::state::commands::{CommandState, Invocation};
use kirin_app::commands::{self, Command};
use kirin_app::context::ProgramContext;
use kirin_app::knowledge::{Classification, Property};
use kirin_core::analysis::SignatureKind;
use kirin_core::data::{DataType, Encoding};
use zgui::prelude::*;

use crate::forms::{
    analysis_options, annotation, classify, export_signatures, function, import_raw_binary,
    knowledge,
};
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
fn apply_classification(
    context: ProgramContext,
    kind: Option<Classification>,
    at: Option<WindowId>,
) {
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

    app.commands
        .register(&commands::IMPORT_RAW, move |invocation: &Invocation| {
            let invocation = invocation.clone();
            import_raw_binary::choose(move |path| {
                crate::workspace::session::import::begin_for(&invocation, path, true)
            });
        });
    app.commands.register_with_state(
        &commands::ANALYZE,
        move |invocation: &Invocation| {
            let Some(panel) = App::get().hub.active_panel(invocation.window) else {
                return;
            };
            let Some(context) = app.hub.contexts.with_untracked(|c| c.get(&panel).cloned()) else {
                return;
            };
            let Some(source) = crate::panels::program::source(panel) else {
                return;
            };
            let program = context.program;
            let target = crate::analysis::runs::Target {
                image: program.image.clone(),
                name: program.name.clone(),
                source,
                program,
            };
            let window = invocation.here.as_ref().map(WindowHandle::id);
            analysis_options::ask(window, vec![target]);
        },
        move |invocation: &Invocation| match App::get().hub.active_context(invocation.window) {
            Some(context) if crate::analysis::runs::running(&context.program.image) => {
                CommandState::disabled(tr!("form-program-analyzing"))
            }
            _ => CommandState::READY,
        },
    );
    app.commands
        .register(&commands::MEMORY_BLOCKS, move |invocation: &Invocation| {
            let Some(panel) = App::get().hub.active_panel(invocation.window) else {
                return;
            };
            let Some(context) = app.hub.contexts.with_untracked(|c| c.get(&panel).cloned()) else {
                return;
            };
            crate::panels::memory_regions::open(context, false);
        });
    for (command, kind) in [
        (&commands::EXPORT_FLIRT, SignatureKind::Flirt),
        (&commands::EXPORT_FID, SignatureKind::Fid),
    ] {
        app.commands
            .register(command, move |invocation: &Invocation| {
                export_signatures::export(invocation, kind)
            });
    }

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
            apply_classification(context, Some(Classification::Data(kind)), at);
        });
    }
    knowledge_command(&commands::DEFINE_STRING, |context, at| {
        let kind = DataType::String(Encoding::Ascii);
        apply_classification(context, Some(Classification::Data(kind)), at);
    });
    app.commands.register_with_state(
        &commands::DISASSEMBLE,
        on_context(|context, at| apply_classification(context, Some(Classification::Code), at)),
        move |invocation| match app.hub.active_context(invocation.window) {
            Some(context) if knowledge::source(&context).is_some() => CommandState::READY,
            _ => CommandState::disabled(tr!("binary-unavailable")),
        },
    );
    knowledge_command(&commands::UNDEFINE, |context, at| {
        apply_classification(context, Some(Classification::Undefined), at)
    });
    knowledge_command(&commands::RESTORE_CLASSIFICATION, |context, at| {
        apply_classification(context, None, at)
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
