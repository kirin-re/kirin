//! Panel that decompiles the function at a program view's cursor.
//!
//! Names, comments, declarations, and types can be edited there in place.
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
                    .map_or_else(|| tr!("panel-decompiler"), Decompiler::title)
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
            placement: crate::state::panels::Placement::Docked,
            requires_open_project: true,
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

/// Adds a decompiler following the window's most recently active program view.
///
/// Falls back to following the active program view if the window has none. Joins the most
/// recently active decompiler's tab group, or the focused group if none exists. Use Move panel…
/// to place it elsewhere.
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
    crate::workspace::dock::shell::add_panel(window, id);
    id
}

/// Adds a decompiler into `target`'s tab group in `frame`, following the window's active program
/// view.
pub fn add_in(frame: crate::workspace::frame::Frame, target: PanelId) -> PanelId {
    let app = App::get();
    let window = frame.main;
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
    crate::workspace::dock::shell::add_panel_in(frame, id, target);
    id
}

/// Shows and focuses a decompiler in the window, adding one if none exists.
///
/// A decompiler that follows the program view shows the function at the cursor.
pub fn show(invocation: &Invocation) {
    let app = App::get();
    let found = crate::workspace::dock::shell::panels_of(invocation.window, KIND)
        .into_iter()
        .next();
    match found {
        Some(id) => {
            crate::workspace::dock::shell::show_panel(id);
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
