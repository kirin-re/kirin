//! Panel that decompiles the function at the cursor of a program view.
//!
//! The decompiler panel decompiles the function at the cursor of the program view and shows the
//! result in a code editor. Names, comments, declarations, and types can be edited there in place.
//!
//! [`register`] adds the `decompiler` panel kind and its commands, `kirin.decompiler`
//! and `kirin.show-decompiler`. The forms that the panel opens (e.g. Change type and Override call
//! signature) are in separate modules.

mod actions;
mod editing;
mod editor_document;
mod identifier_menu;
pub mod languages;
mod menu;
mod model;
mod output_language;
mod reference_navigation;
mod refresh;
mod search;
mod semantic_style;
mod status;
mod structure_from_uses;
mod suggested_types;
mod type_completion;
mod view;
mod zoom;

use kirin_app::commands;
use std::rc::Rc;

use crate::state::App;
use crate::state::commands::Invocation;
use crate::state::panels::KindSpec;
use kirin_app::navigation::{Binding, PanelId};
use zgui::prelude::*;

pub use model::Decompiler;
pub use view::DecompilerViewProps;

/// Panel kind name that the dock and session use.
pub const KIND: &str = "decompiler";

/// Registers the decompiler panel kind and its commands. `main` calls this once at startup.
pub fn register() {
    let app = App::get();
    app.panels.register_kind(
        KIND,
        KindSpec {
            title: Rc::new(move |id| {
                app.panels
                    .get::<Decompiler>(id)
                    .map_or_else(|| "Decompiler".to_owned(), Decompiler::title)
            }),
            tooltip: Rc::new(|_| None),
            view: Rc::new(|id| AnyView::new(view! { DecompilerView(panel = id) })),
            menu: Some(Rc::new(move |id| view::panel_menu(id))),
            save: Rc::new(move |id| app.panels.get::<Decompiler>(id).map(Decompiler::save)),
            restore: Rc::new(move |id, value| {
                app.panels
                    .insert(id, KIND, || Decompiler::restore(id, &value));
                Ok(())
            }),
            placed: Some(Rc::new(move |id, window| {
                if let Some(model) = app.panels.get::<Decompiler>(id) {
                    model.place(window);
                }
            })),
        },
    );
    app.commands
        .register(&commands::DECOMPILER, move |invocation| {
            add(invocation);
        });
    app.commands
        .register(&commands::SHOW_DECOMPILER, move |invocation| {
            show(invocation)
        });
}

/// Adds a decompiler that follows the program view that was last active in the window.
///
/// If the window has no such view, the decompiler follows the active program view. It joins the tab
/// group of the most recently active decompiler, or the focused group if there is none. Move panel…
/// places it elsewhere.
pub fn add(invocation: &Invocation) -> PanelId {
    let app = App::get();
    let window = invocation.window;
    let binding = app
        .hub
        .sources
        .with_untracked(|sources| sources.last_active.get(&window).copied())
        .map_or(Binding::FollowActive, Binding::FollowView);
    let id = kirin_app::identity::allocate();
    let model = app
        .panels
        .insert(id, KIND, || Decompiler::new(id, binding, 1.0));
    model.place(window);
    crate::workspace::shell::add_panel(window, id);
    id
}

/// Shows and focuses a decompiler of the window, and adds one if there is none.
///
/// A decompiler that follows the program view shows the function at the cursor.
pub fn show(invocation: &Invocation) {
    let app = App::get();
    let found = crate::workspace::shell::panels_of(invocation.window, KIND)
        .into_iter()
        .next();
    match found {
        Some(id) => {
            crate::workspace::shell::show_panel(id);
            if let Some(handle) = app
                .panels
                .get::<Decompiler>(id)
                .and_then(|model| model.editor.get_untracked())
            {
                handle.focus();
            }
        }
        None => {
            add(invocation);
        }
    }
}
