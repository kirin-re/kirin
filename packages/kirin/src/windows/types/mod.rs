//! The Types window, one for each program.
//!
//! Code outside the window changes types with `commit` and `delete`. Other code copies them as C
//! with `copy_as_c`.

// `view!` needs a closure for each `if` and `for` condition, and it refuses a name bound to one.
// A named condition is therefore written `move || name()`, which the lint reports as redundant.

pub mod c_language;
mod project;
mod window;

use kirin_app::commands;

use crate::state::App;
use crate::widgets::alerts::Tone;
use kirin_app::context::ProgramContext;
use kirin_app::knowledge::types::TypeEdit;
use kirin_core::program::Program;
use kirin_core::types::TypeId;
use zgui::prelude::*;

pub use project::{commit, program_untracked};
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

/// Registers the handler of the Types command. The binary calls it once at startup.
pub fn register() {
    let app = App::get();
    // The dispatcher checks the `Knowledge` requirement. The handler therefore runs only with a
    // program open and its project ready.
    app.commands.register(&commands::TYPES, move |invocation| {
        if let Some(context) = app.hub.active_context(invocation.window) {
            open(context, None);
        }
    });
}

/// Copies type `id` of `program`'s project as C to the clipboard.
pub fn copy_as_c(program: &Program, id: TypeId) {
    let Some(document) = crate::project::knowledge::snapshot(&program.image) else {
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

/// Deletes type `id` and untypes the data that uses it.
///
/// A type that another type uses is refused. The refusal appears as a toast in
/// `window`, the window that sent the request.
pub fn delete(context: ProgramContext, id: TypeId, window: Option<WindowId>) {
    let app = App::get();
    let Some(document) = crate::project::knowledge::snapshot(&context.program.image) else {
        return;
    };
    let program = project::program_untracked(&context.program);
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
    zgui::reactive::spawn_detached(async move {
        if let Err(error) = project::commit(program, label, vec![TypeEdit::Remove(id)]).await {
            app.toasts.show(window, Tone::Error, error);
        }
    });
}
