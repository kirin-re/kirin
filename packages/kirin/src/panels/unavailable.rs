//! Placeholder for a saved panel of a kind this build cannot open.
//!
//! It keeps the saved state unchanged, so a later build that knows the kind can restore the panel.

use crate::state::App;
use crate::state::panels::{KindSpec, PanelKind};
use crate::widgets::icons;
use kirin_app::navigation::PanelId;
use std::rc::Rc;
use zgui::prelude::*;

use crate::widgets::panel_state::{EmptyStateProps, Tone};

/// The kind its models are registered under.
pub const KIND: PanelKind = "kirin.unavailable";

/// A saved panel that this build cannot open, with the name of its kind and its saved state.
#[derive(Clone, Debug)]
pub struct Unavailable {
    /// The saved kind (`kirin.program`, or a kind of a later build).
    pub name: String,
    /// Its saved state, written back unchanged.
    pub state: serde_json::Value,
}

/// Adds the placeholder model for panel `id`, of a kind this build cannot restore.
///
/// Saving the session writes [`saved`]'s kind and state in its place.
pub fn insert(app: App, id: PanelId, name: impl Into<String>, state: serde_json::Value) {
    let model = Unavailable {
        name: name.into(),
        state,
    };
    app.panels.insert(id, KIND, move || model);
}

/// Returns the original kind and saved state of placeholder `id`, for the session.
pub fn saved(app: App, id: PanelId) -> Option<Unavailable> {
    app.panels.get::<Unavailable>(id)
}

pub(crate) fn register(app: App) {
    let name = move |id: PanelId| {
        app.panels
            .get::<Unavailable>(id)
            .map_or_else(|| "Panel".to_owned(), |m| m.name)
    };
    app.panels.register_kind(
        KIND,
        KindSpec {
            title: Rc::new(move |id| format!("{} (unavailable)", name(id))),
            tooltip: Rc::new(|_| None),
            view: Rc::new(move |id| {
                let name = name(id);
                AnyView::new(view! {
                    EmptyState(
                        icon = icons::CIRCLE_ALERT,
                        tone = Tone::Warning,
                        title = "Panel unavailable".to_owned(),
                        detail = format!("This build cannot open {name}. Its saved state is kept.")
                    )
                })
            }),
            menu: None,
            save: Rc::new(move |id| app.panels.get::<Unavailable>(id).map(|m| m.state)),
            restore: Rc::new(|_, _| Err("A placeholder is restored under its own kind".into())),
            placed: None,
        },
    );
}
