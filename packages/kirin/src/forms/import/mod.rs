//! These are the import wizards, the memory map editor, and the Analysis options dialog.
//!
//! These flows are shown as modal dialogs over a window through
//! `crate::widgets::dialogs::show_modal`. They take the window that they concern, where `None`
//! means the window whose modal host registered last. The user's decision is passed to a callback
//! on the UI thread. Cancelling calls nothing.
//!
//! - [`raw::open`] runs the raw-import wizard, which asks for the processor and then the memory
//!   map. [`raw::choose`] picks the file to import.
//! - [`archive::pick`] lets the user pick members of a static library to import into one project.
//! - [`target::ask`] asks whether to add an import to the project of the window or open it in a new
//!   window.
//! - [`analysis::ask`] shows the Analysis options dialog.
//! - [`recovery::check`] offers crash reports and unsaved working copies at startup.
//! - [`signatures::export`] exports FLIRT signatures and Function ID databases from File ▸ Export.

// `view!` needs a closure wherever a value changes, as in `if move || shown()`. Clippy would
// call those closures redundant, so the crate allows `clippy::redundant_closure`.

pub mod analysis;
pub mod archive;
pub mod raw;
pub mod recovery;
pub mod signatures;
pub mod target;

use crate::state::App;
use crate::state::commands::{CommandState, Invocation};
use kirin_app::commands;
use kirin_core::analysis::SignatureKind;
use zgui::prelude::*;

/// Registers the import commands (`kirin.import-raw`, `kirin.analyze`, `kirin.memory-blocks`,
/// `kirin.export-flirt`, and `kirin.export-fid`).
///
/// Called once at startup.
pub fn register() {
    let app = App::get();
    app.commands
        .register(&commands::IMPORT_RAW, move |invocation: &Invocation| {
            let invocation = invocation.clone();
            raw::choose(move |path| crate::workspace::import::begin_for(&invocation, path, true));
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
            analysis::ask(window, vec![target]);
        },
        move |invocation: &Invocation| match App::get().hub.active_context(invocation.window) {
            Some(context) if crate::analysis::runs::running(&context.program.image) => {
                CommandState::disabled("The program is being analyzed")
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
            crate::windows::memory_regions::open(
                context,
                crate::panels::program::source(panel),
                false,
            );
        });
    for (command, kind) in [
        (&commands::EXPORT_FLIRT, SignatureKind::Flirt),
        (&commands::EXPORT_FID, SignatureKind::Fid),
    ] {
        app.commands
            .register(command, move |invocation: &Invocation| {
                signatures::export(invocation, kind)
            });
    }
}
