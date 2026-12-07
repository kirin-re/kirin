//! The Types window, one for each program.
//!
//! Code outside the window edits types through `commit` and `delete`, and copies them as C through
//! `copy_as_c`.

// `view!` takes a closure for every `if` and `for` and refuses a name that holds one, so a named
// condition is written `move || name()`, which this lint calls redundant.

pub mod c_language;
mod project;
mod window;

use std::sync::Arc;

use crate::state::App;
use crate::widgets::alerts::Tone;
use kirin_app::context::ProgramContext;
use kirin_app::knowledge::types::TypeEdit;
use kirin_core::program::Program;
use kirin_core::types::TypeId;
use zgui::prelude::*;

pub use window::{create, open};

/// The kind of type that New creates.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NewKind {
    Struct,
    Union,
    Enum,
    Typedef,
}

impl NewKind {
    /// Each kind with its menu label.
    pub const ALL: [(NewKind, &'static str); 4] = [
        (NewKind::Struct, "Structure"),
        (NewKind::Union, "Union"),
        (NewKind::Enum, "Enumeration"),
        (NewKind::Typedef, "Typedef"),
    ];
}

/// Registers `kirin.types`. The binary calls it once at startup.
pub fn register(app: App) {
    // The command runs only with a program open and its project ready. The dispatcher checks
    // the command's `knowledge` capability.
    app.commands.register("kirin.types", move |invocation| {
        if let Some(context) = app.hub.active_context(invocation.window) {
            open(app, context, None);
        }
    });
}

/// Copies type `id` of `program`'s project as C to the clipboard.
pub fn copy_as_c(_app: App, program: &Program, id: TypeId) {
    let Some(document) = project::snapshot_untracked(&program.image) else {
        return;
    };
    let table = document.types(program);
    if table.get(id).is_none() {
        return;
    }
    let text = table.to_c(id, program.layout, true);
    if let Some(clipboard) = try_use_clipboard() {
        clipboard.set_text(ClipboardKind::Standard, text);
    }
}

/// Deletes type `id`, untyping the data typed with it.
///
/// A type that another type uses is refused, with a toast in `window`, the window it was asked in.
pub fn delete(app: App, context: ProgramContext, id: TypeId, window: Option<WindowId>) {
    let Some(document) = project::snapshot_untracked(&context.program.image) else {
        return;
    };
    let program = project::program_untracked(app, &context.program);
    let table = document.types(&program);
    let Some(def) = table.get(id) else {
        return;
    };
    let name = def.name.clone();
    let uses = document.type_uses(&program, id).unwrap_or_default();
    if let Some(user) = uses.types.first() {
        let user = table.get(*user).map_or("another type", |d| d.name.as_str());
        app.toasts.show(
            window,
            Tone::Warning,
            format!("{name} is used by {user}; change or delete that first."),
        );
        return;
    }
    let label = if uses.data.is_empty() {
        format!("Delete type {name}")
    } else {
        format!("Delete type {name} and untype {} items", uses.data.len())
    };
    commit(app, program, label, vec![TypeEdit::Remove(id)], |_| {});
}

/// Applies `edits` as one transaction on the project holding `program`.
///
/// `label` names the undo step, and `done` receives the error, if any.
/// `done` runs even when the window that asked has closed.
pub fn commit(
    _app: App,
    program: Arc<Program>,
    label: String,
    edits: Vec<TypeEdit>,
    done: impl FnOnce(Option<String>) + 'static,
) {
    project::commit(program, label, edits, done);
}

/// Returns the program that edits of `opened`'s image compose over.
///
/// That is its latest baseline, or `opened` when analysis has published none.
pub fn edit_program(app: App, opened: &Arc<Program>) -> Arc<Program> {
    project::program_untracked(app, opened)
}
