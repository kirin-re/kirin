//! References panel for the selection of the followed program view.
//!
//! The Follow target window uses the same table, but lists only outgoing references.

mod rows;
mod table;

use crate::state::App;
use crate::widgets::source_menu::SourceToggleProps;
use zgui::prelude::*;
use zgui::reactive::{RenderEffect, UnsyncCallback};

use kirin_app::context::ProgramContext;
use kirin_app::navigation::PanelId;

use crate::panels::sidebar::actions;
use crate::panels::sidebar::bound::Bound;
use crate::panels::sidebar::companion::Companion;

pub use table::{ReferenceTable, ReferenceTableViewProps};

/// State of a References panel. It is kept while the view of the panel is rebuilt.
#[derive(Clone, Copy)]
pub struct References {
    pub table: ReferenceTable,
    /// Address that the table shows in place of the selection, while the selection stays put.
    held: StoredValue<Option<Hold>, LocalStorage>,
}

/// Address that the table shows while the selection of one program view stays at another address.
///
/// After the list navigates the program view, the table keeps the references that it showed before
/// the jump. Show references holds the table on an address without moving the selection.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Hold {
    source: PanelId,
    selected: u64,
    shown: u64,
}

impl Default for References {
    fn default() -> Self {
        Self::new()
    }
}

impl References {
    /// Creates the state of a References panel in the compact layout.
    pub fn new() -> Self {
        Self {
            table: ReferenceTable::new(false, true),
            held: StoredValue::new_local(None),
        }
    }

    /// Shows the references to `address` without moving the selection of the program view.
    ///
    /// The table returns to the selection once the selection moves. `bound` is the binding of the
    /// panel.
    pub fn hold(self, bound: Bound, context: &ProgramContext, address: u64) {
        self.held.set_value(Some(Hold {
            source: context.source,
            selected: context.address(),
            shown: address,
        }));
        // A panel that follows another program view shows the address when it follows this one.
        if bound
            .retained
            .with_untracked(|c| c.as_ref().is_some_and(|c| c.source == context.source))
        {
            self.table.show(context.clone(), address);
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
    // The list follows the selection, except while a hold applies to it.
    let follow = RenderEffect::new(move |_| {
        // Knowledge edits rebuild the rows too.
        app.hub.projects.track();
        let Some(context) = bound.retained.get() else {
            return;
        };
        let selected = context.address();
        let held = references
            .held
            .get_value()
            .filter(|hold| hold.source == context.source && hold.selected == selected);
        if held.is_none() {
            references.held.set_value(None);
        }
        table.show(context, held.map_or(selected, |hold| hold.shown));
    });
    on_cleanup_local(move || drop(follow));
    let activate = UnsyncCallback::new(move |address: u64| {
        if bound.source_closed.get_untracked() {
            return;
        }
        if let Some(context) = bound.context() {
            references.held.set_value(Some(Hold {
                source: context.source,
                selected: address,
                shown: table.shown(),
            }));
            actions::go(&context, address, false);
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
