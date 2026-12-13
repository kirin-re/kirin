//! Types panel, which edits the types of the project of its program.
//!
//! Code outside the panel changes types with `commit` and `delete`, and copies them as C with
//! `copy_as_c`.

// `view!` needs a closure for each `if` and `for` condition, and it refuses a name bound to one.
// A named condition is therefore written `move || name()`, which the lint reports as redundant.

pub mod c_language;
mod editor;
mod project;

use kirin_app::commands;
use kirin_app::knowledge::action::Action;

use crate::state::App;
use crate::widgets::alerts::Tone;
use kirin_app::context::ProgramContext;
use kirin_app::knowledge::types::TypeEdit;
use kirin_core::program::Program;
use kirin_core::types::TypeId;
use zgui::prelude::*;

pub use editor::{create, open, open_field};
pub use project::{commit, program_untracked};

/// Kind of type that New creates.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum NewKind {
    Struct,
    Union,
    Enum,
    Typedef,
}

impl NewKind {
    /// Every kind in menu order.
    pub const ALL: [NewKind; 4] = [
        NewKind::Struct,
        NewKind::Union,
        NewKind::Enum,
        NewKind::Typedef,
    ];

    /// Returns the menu label of the kind.
    pub fn label(self) -> String {
        match self {
            NewKind::Struct => tr!("type-kind-structure"),
            NewKind::Union => tr!("type-kind-union"),
            NewKind::Enum => tr!("type-kind-enumeration"),
            NewKind::Typedef => tr!("type-kind-typedef"),
        }
    }
}

/// Registers the Types panel kind and the Types command. The binary calls it once at startup.
pub fn register() {
    let app = App::get();
    crate::panels::bound::register(editor::kind());
    // The dispatcher checks the `Knowledge` requirement, so the handler runs only with a program
    // open and its project ready.
    app.commands.register(&commands::TYPES, move |invocation| {
        if let Some(context) = app.hub.active_context(invocation.window) {
            open(context, None);
        }
    });
}

/// Copies type `id` of the project of `program` as C to the clipboard.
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
/// A type that another type uses is refused. The refusal appears as a toast in `window`, the window
/// from which the request came.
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
        let message = match table.get(*user) {
            Some(user) => tr!(
                "type-in-use",
                name = name.as_str(),
                user = user.name.as_str()
            ),
            None => tr!("types-in-use-by-unknown", name = name.as_str()),
        };
        app.toasts.show(window, Tone::Warning, message);
        return;
    }
    let action = Action::DeleteType {
        name: name.clone(),
        untyped: uses.data.len(),
    };
    zgui::reactive::spawn_detached(async move {
        if let Err(error) = project::commit(program, action, vec![TypeEdit::Remove(id)]).await {
            app.toasts.show(window, Tone::Error, error);
        }
    });
}
