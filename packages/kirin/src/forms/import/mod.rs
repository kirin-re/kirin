//! Import wizards, the memory map editor and the Analysis options dialog.
//!
//! These flows show as modal dialogs over a window through `crate::widgets::dialogs::show_modal`.
//! They take the window they concern, where `None` means the window whose modal host registered
//! last. The user's decision arrives through a callback on the UI thread, and cancelling calls
//! nothing.
//!
//! - [`raw::open`] runs the raw-import wizard, which asks for the processor and then the memory
//!   map. [`raw::choose`] picks the file to import.
//! - [`archive::pick`] lets the user pick members of a static library to import into one project.
//! - [`target::ask`] asks whether to add an import to the window's project or open it in a new
//!   window.
//! - [`analysis::ask`] shows the Analysis options dialog.
//! - [`recovery::check`] offers crash reports and unsaved working copies at startup.
//! - [`signatures::export`] exports FLIRT signatures and Function ID databases from File ▸ Export.

// `view!` needs a closure wherever a value changes (`if move || shown()`), which clippy
// reads as redundant.

mod active;
pub mod analysis;
pub mod archive;
pub mod raw;
pub mod recovery;
pub mod signatures;
pub mod target;

use crate::state::App;
use crate::state::commands::{CommandState, Invocation};
use kirin_core::analysis::SignatureKind;
use zgui::prelude::*;

/// Registers the import commands, such as `kirin.import-raw` and `kirin.analyze`.
///
/// The others are `kirin.memory-blocks`, `kirin.export-flirt` and `kirin.export-fid`.
///
/// Called once at startup.
pub fn register(app: App) {
    let commands = app.commands;
    commands.register("kirin.import-raw", move |invocation: &Invocation| {
        let invocation = invocation.clone();
        raw::choose(move |path| crate::workspace::import::begin_for(&invocation, path, true));
    });
    commands.register_with_state(
        "kirin.analyze",
        move |invocation: &Invocation| {
            let Some(panel) = active::panel(app, invocation) else {
                return;
            };
            let Some(context) = app.hub.contexts.with_untracked(|c| c.get(&panel).cloned()) else {
                return;
            };
            let Some(source) = active::source(app, panel) else {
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
            analysis::ask(app, window, vec![target]);
        },
        move |invocation: &Invocation| {
            let Some(context) = active::context(app, invocation) else {
                return CommandState::disabled("Open a program first");
            };
            if crate::analysis::runs::running(&context.program.image) {
                return CommandState::disabled("The program is being analyzed");
            }
            CommandState::READY
        },
    );
    commands.register_with_state(
        "kirin.memory-blocks",
        move |invocation: &Invocation| {
            let Some(panel) = active::panel(app, invocation) else {
                return;
            };
            let Some(context) = app.hub.contexts.with_untracked(|c| c.get(&panel).cloned()) else {
                return;
            };
            crate::windows::memory_regions::open(app, context, active::source(app, panel), false);
        },
        move |invocation: &Invocation| active::require_knowledge(app, invocation),
    );
    for (id, kind) in [
        ("kirin.export-flirt", SignatureKind::Flirt),
        ("kirin.export-fid", SignatureKind::Fid),
    ] {
        commands.register_with_state(
            id,
            move |invocation: &Invocation| signatures::export(app, invocation, kind),
            move |invocation: &Invocation| active::require_program(app, invocation),
        );
    }
}
