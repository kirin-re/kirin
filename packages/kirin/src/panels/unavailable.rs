//! Placeholder for a saved panel whose kind this build cannot open.
//!
//! Preserves the saved state unchanged so that a later build supporting the kind can restore it.

use crate::state::App;
use crate::state::panels::{KindSpec, PanelKind};
use crate::widgets::icons;
use kirin_app::navigation::PanelId;
use std::rc::Rc;
use zgui::prelude::*;

use crate::widgets::panel_state::{EmptyStateProps, Tone};

/// Panel kind used to register placeholder models.
pub const KIND: PanelKind = "kirin.unavailable";

/// Placeholder panel model storing the saved kind name and state.
#[derive(Clone, Debug)]
pub struct Unavailable {
    /// Saved kind (`kirin.program`, or a kind from a later build).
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
            .map_or_else(|| tr!("panel-unknown"), |m| m.name)
    };
    app.panels.register_kind(
        KIND,
        KindSpec {
            title: Rc::new(move |id| tr!("unavailable-suffix", name = name(id))),
            tooltip: Rc::new(|_| None),
            view: Rc::new(move |id| {
                let name = name(id);
                AnyView::new(view! {
                    EmptyState(
                        icon = icons::CIRCLE_ALERT,
                        tone = Tone::Warning,
                        title = tr!("panels-unavailable"),
                        detail = tr!("panels-unavailable-detail", kind = name)
                    )
                })
            }),
            menu: None,
            save: Rc::new(move |id| app.panels.get::<Unavailable>(id).map(|m| m.state)),
            restore: Rc::new(|_, _| Err("A placeholder is restored under its own kind".into())),
            placement: crate::state::panels::Placement::Docked,
            requires_open_project: false,
            placed: None,
        },
    );
}
