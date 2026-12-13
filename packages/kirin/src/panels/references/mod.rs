//! References panel for the followed program view's selection.
//!
//! The Follow target panel uses the same table, but lists only outgoing references.

mod rows;
mod table;

use std::rc::Rc;

use kirin_app::commands;
use kirin_app::context::ProgramContext;
use kirin_app::navigation::{Binding, PanelId};
use zgui::prelude::*;
use zgui::reactive::{RenderEffect, UnsyncCallback};

use crate::panels::bound::{self, Bound, BoundToggleProps, Kind, actions};
use crate::state::App;
use crate::state::panels::{PanelKind, Placement};

pub use table::{ReferenceTable, ReferenceTableViewProps};

/// Kind of the References panel.
pub const KIND: PanelKind = "references";

/// Returns the description of the References panel kind.
pub fn kind() -> Kind<References> {
    Kind {
        id: KIND,
        title: Rc::new(|| tr!("panel-references")),
        placement: Placement::Detached(640.0, 480.0),
        create: Rc::new(|_, _| References::new()),
        view: Rc::new(|references, bound| {
            AnyView::new(view! { ReferencesView(references = references, bound = bound) })
        }),
        state: None,
    }
}

/// Registers the References panel kind and its commands.
///
/// The References panel command adds a new panel. The References command shows references for
/// the active view's selection in the window's panel, opening one if needed.
pub fn register() {
    let app = App::get();
    bound::register(kind());
    app.commands
        .register(&commands::REFERENCES_PANEL, |invocation| {
            bound::add(&kind(), invocation.window);
        });
    app.commands.register_with_state(
        &commands::REFERENCES,
        |invocation| {
            bound::reveal(&kind(), invocation.window, Binding::FollowActive);
        },
        bound::needs_program,
    );
}

/// Shows references to `address` in program view `source`'s program.
///
/// Leaves the view's selection in place so that other panels following it, such as the
/// decompiler, stay put. The References panel lists references to `address` until the selection
/// moves.
pub fn show(source: PanelId, address: u64) {
    let app = App::get();
    let Some(context) = app.hub.contexts.with_untracked(|c| c.get(&source).cloned()) else {
        return;
    };
    let Some(window) = app.hub.window_of(source) else {
        return;
    };
    let panel = bound::reveal(&kind(), window, Binding::FollowActive);
    panel.model.hold(panel.bound, &context, address);
}

/// State for a References panel, preserved across view rebuilds.
#[derive(Clone, Copy)]
pub struct References {
    pub table: ReferenceTable,
    /// Address shown by the table in place of the selection while the selection stays put.
    held: StoredValue<Option<Hold>, LocalStorage>,
}

/// Address shown by the table while a program view's selection stays at another address.
///
/// After the list navigates the program view, the table keeps the references it showed before
/// the jump. "Show references" also holds the table on an address without moving the selection.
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
    /// Creates a References panel state in the compact layout.
    pub fn new() -> Self {
        Self {
            table: ReferenceTable::new(false, true),
            held: StoredValue::new_local(None),
        }
    }

    /// Shows references to `address` without moving the program view's selection.
    ///
    /// The table returns to the selection once the selection moves. `bound` is the panel's binding.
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
fn ReferencesView(references: References, bound: Bound) -> impl IntoView {
    install_stylesheet("kirin-references", include_str!("references.css"));
    let app = App::get();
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
    view! {
        box(class = "kirin-references") {
            ReferenceTableView(model = table, on_activate = activate) {
                BoundToggle(bound = bound)
            }
        }
    }
}
