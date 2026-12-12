//! A placeholder panel stands in for a saved panel of a kind that this build cannot open.
//!
//! The placeholder writes the saved state back unchanged so that a later build that supports the
//! kind can restore the panel.

use crate::state::App;
use crate::state::panels::{KindSpec, PanelKind};
use crate::widgets::icons;
use kirin_app::navigation::PanelId;
use std::rc::Rc;
use zgui::prelude::*;

use crate::widgets::panel_state::{EmptyStateProps, Tone};

/// Panel kind under which placeholder models are registered.
pub const KIND: PanelKind = "kirin.unavailable";

/// Model of a placeholder panel. It contains the saved kind name and state.
#[derive(Clone, Debug)]
pub struct Unavailable {
    /// Saved kind (`kirin.program`, or a kind of a later build).
    pub name: String,
    /// Saved state of the panel. It is written back unchanged.
    pub state: serde_json::Value,
}

/// Adds the placeholder model for panel `id`, whose kind this build cannot restore.
///
/// Saving the session writes the saved kind and state in place of the placeholder kind.
pub fn insert(id: PanelId, name: impl Into<String>, state: serde_json::Value) {
    let app = App::get();
    let model = Unavailable {
        name: name.into(),
        state,
    };
    app.panels.insert(id, KIND, move || model);
}

/// Registers the placeholder kind. Each placeholder panel is titled with its saved kind name.
pub(crate) fn register() {
    let app = App::get();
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
