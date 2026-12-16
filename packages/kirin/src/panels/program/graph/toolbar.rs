//! Graph toolbar with fit, center, zoom, and overview buttons.

use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;

use crate::panels::program::graph::context::{Request, Requests};
use crate::panels::program::graph::state::GraphState;
use crate::widgets::graph::GraphToolbarProps;

#[component]
pub(crate) fn Toolbar(state: GraphState, requests: Requests) -> impl IntoView {
    let app = crate::state::App::get();
    view! {
        row(
            class = "kirin-toolbar kirin-graph-toolbar",
            attr:data-key-context = "ProgramControls",
            on:pointer_up = move |_| requests(Request::Focus),
            // Only let workspace-bound keys pass through so that program view shortcuts stay inactive on
            // these controls. Enter and Space still activate the focused button.
            on:key_down = move |ev| {
                let chords = crate::state::keys::chords(ev);
                let workspace = crate::state::keys::Scopes { workspace: true, program: false };
                if app.keymap.resolve(&chords, workspace).is_none() {
                    ev.stop_propagation();
                }
            }
        ) {
            GraphToolbar(
                viewport = state.viewport,
                fit_label = tr!("graph-fit-function"),
                center_label = tr!("graph-center-selection"),
                on_fit = UnsyncCallback::new(move |()| state.fit()),
                on_center = UnsyncCallback::new(move |()| state.center())
            )
        }
    }
}
