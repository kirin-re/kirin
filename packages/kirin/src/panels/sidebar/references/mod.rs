//! The References panel, which lists what refers to the followed view's selection and what it
//! refers to.
//!
//! The table is also used by the Follow target window, which lists only targets.

mod rows;
mod table;

use crate::state::App;
use crate::widgets::source_menu::SourceToggleProps;
use zgui::prelude::*;
use zgui::reactive::{RenderEffect, UnsyncCallback};

use crate::panels::sidebar::actions;
use crate::panels::sidebar::companion::Companion;

pub use table::{ReferenceTable, ReferenceTableViewProps};

/// State of a References panel, kept while its view is rebuilt.
#[derive(Clone, Copy)]
pub struct References {
    pub table: ReferenceTable,
    /// The address the list last took the program view to.
    ///
    /// While the view's selection stays there, the list keeps showing the references it was
    /// chosen from.
    jumped: StoredValue<Option<u64>, LocalStorage>,
}

impl Default for References {
    fn default() -> Self {
        Self::new()
    }
}

impl References {
    pub fn new() -> Self {
        Self {
            table: ReferenceTable::new(false, true),
            jumped: StoredValue::new_local(None),
        }
    }
}

#[component]
pub fn ReferencesView(companion: Companion) -> impl IntoView {
    let app = App::get();
    let bound = companion.bound;
    let references = companion
        .references
        .expect("a References panel has a references table");
    let table = references.table;
    // The list follows the selection, except to an address it took the view to itself.
    let follow = RenderEffect::new(move |_| {
        // Knowledge edits rebuild the rows too.
        app.hub.projects.track();
        let Some(context) = bound.retained.get() else {
            return;
        };
        let selected = context.address();
        let jumped = references.jumped.get_value() == Some(selected);
        if !jumped {
            references.jumped.set_value(None);
        }
        let address = if jumped && table.context.with_untracked(Option::is_some) {
            table.shown()
        } else {
            selected
        };
        table.show(context, address);
    });
    on_cleanup_local(move || drop(follow));
    let activate = UnsyncCallback::new(move |address: u64| {
        if bound.source_closed.get_untracked() {
            return;
        }
        if let Some(context) = bound.context() {
            references.jumped.set_value(Some(address));
            actions::go(app, &context, address, false);
        }
    });
    let source = Signal::derive_local(move || bound.source_state());
    view! {
        box(class = "kirin-references") {
            ReferenceTableView(model = table, on_activate = activate) {
                SourceToggle(state = source, on_change = UnsyncCallback::new(move |mode| bound.apply(mode)))
            }
        }
    }
}
