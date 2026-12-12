//! The decompiler panel.
//!
//! It decompiles the function at the program view's cursor and shows the result in a code editor,
//! where names, comments, declarations and types can be edited in place.
//!
//! [`register`] adds the `decompiler` panel kind and the commands that open one, `kirin.decompiler`
//! and `kirin.show-decompiler`. The forms the panel opens, such as Change type and Override call
//! signature, are in separate modules.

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

/// The panel kind name the dock and the session use.
pub const KIND: &str = "decompiler";

/// Registers the decompiler panel kind and its commands. Called once at startup.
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

/// Adds a decompiler following the window's active program view.
///
/// It joins the tab group of another decompiler, or the focused group. Move panel… puts it anywhere
/// else.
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

/// Shows and focuses a decompiler the window has, adding one when there is none.
///
/// The decompiler follows the program view, so it shows the cursor's function.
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
