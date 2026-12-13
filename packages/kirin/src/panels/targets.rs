//! Follow target panel with the targets of one address.
//!
//! Follow target opens the panel for an address that has several targets. The panel is bound to the
//! program view from which it was opened. When that view loads a newer program, the panel lists the
//! targets of the same address in it.

use std::rc::Rc;

use kirin_app::context::ProgramContext;
use kirin_app::navigation::Binding;
use serde_json::json;
use zgui::prelude::*;
use zgui::reactive::{RenderEffect, UnsyncCallback};

use crate::panels::bound::{self, Bound, BoundToggleProps, Kind, State};
use crate::panels::references::{ReferenceTable, ReferenceTableViewProps};
use crate::state::App;
use crate::state::panels::{PanelKind, Placement};

/// Kind of the Follow target panel.
pub const KIND: PanelKind = "targets";

/// Returns the description of the Follow target panel kind.
///
/// The model is the table of targets. The session saves the address whose targets it lists.
pub fn kind() -> Kind<ReferenceTable> {
    Kind {
        id: KIND,
        title: Rc::new(|| tr!("panel-follow-target")),
        placement: Placement::Detached(800.0, 540.0),
        create: Rc::new(|_, _| ReferenceTable::new(true, false)),
        view: Rc::new(|table, bound| {
            AnyView::new(view! { TargetsView(table = table, bound = bound) })
        }),
        state: Some(State {
            save: Rc::new(|table: ReferenceTable| json!({ "address": table.shown() })),
            restore: Rc::new(|table: ReferenceTable, state| {
                let address = state["address"]
                    .as_u64()
                    .ok_or("the saved Follow target panel has no address")?;
                table.address.set(address);
                Ok(())
            }),
        }),
    }
}

/// Registers the Follow target panel kind.
pub fn register() {
    bound::register(kind());
}

/// Shows the Follow target panel with the targets of the address that `context` selects.
///
/// The panel is bound to the program view of `context`.
pub fn show(context: ProgramContext) {
    let app = App::get();
    let Some(window) = app.hub.window_of(context.source) else {
        return;
    };
    let panel = bound::reveal(&kind(), window, Binding::FollowView(context.source));
    let address = context.address();
    panel.model.show(context, address);
}

#[component]
fn TargetsView(table: ReferenceTable, bound: Bound) -> impl IntoView {
    let app = App::get();
    let sync = RenderEffect::new(move |_| {
        // Knowledge edits rebuild the rows too.
        app.hub.projects.track();
        if let Some(context) = bound.retained.get() {
            table.show(context, table.shown());
        }
    });
    on_cleanup_local(move || drop(sync));
    let activate = UnsyncCallback::new(move |address: u64| {
        if bound.source_closed.get_untracked() {
            return;
        }
        if let Some(context) = bound.context()
            && context.program.regions.iter().any(|r| r.contains(address))
        {
            crate::panels::program::navigate(context.source, address);
        }
    });
    // The table gets focus once it is mounted.
    let focus = table.table.port;
    let focused = RenderEffect::new(move |_| {
        if focus.get().is_some() {
            focus.focus();
        }
    });
    on_cleanup_local(move || drop(focused));
    view! {
        ReferenceTableView(model = table, on_activate = activate) {
            BoundToggle(bound = bound)
        }
    }
}
