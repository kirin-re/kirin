//! Layout of a program view from its toolbar, analysis notice, and listing or graph.

use kirin_app::navigation::Presentation;
use zgui::prelude::*;

use super::keys;
use super::toolbar::ToolbarProps;
use crate::panels::program::analysis_notice::{AnalysisNoticeProps, PcodeNoticeProps};
use crate::panels::program::graph::host::GraphPresentationProps;
use crate::panels::program::linear::LinearListingProps;
use crate::panels::program::linear::hover::{self, PreviewCardProps};
use crate::panels::program::model::ProgramModel;

// `view!`'s `if` and `for` take a closure expression, even around a named closure.
#[allow(clippy::redundant_closure)]
#[component]
pub fn ProgramPanel(model: ProgramModel) -> impl IntoView {
    install_stylesheet("kirin-program-panel", include_str!("panel.css"));
    let root = NodeRef::new();
    model.root.set_value(Some(root));
    on_cleanup_local(move || {
        let _ = model.root.try_update_value(|r| {
            if *r == Some(root) {
                *r = None;
            }
        });
    });
    let clipboard = try_use_clipboard();
    let here = try_use_window().map(|w| w.id());
    let graph = move || model.presentation.get() == Presentation::Graph;
    let toolbar = NodeRef::new();
    let area = NodeRef::new();
    let move_timers = Timers::current();
    let leave_timers = move_timers.clone();
    view! {
        column(
            node_ref = root,
            class = "kl-panel",
            tabindex = Focus::Programmatic,
            on:focus_in = move |_| model.publish(true),
            on:key_up = move |ev| {
                let held = ev.modifiers.primary();
                model.text.set_command(held);
                model.graph.text_selection().set_command(held);
            },
            on:key_down = move |ev| {
                // Keys pressed in the toolbar are for its controls.
                if focus_is_text_entry() || toolbar.contains(ev.target) {
                    return;
                }
                if keys::handle(model, ev, clipboard.as_ref(), here) {
                    ev.stop_propagation();
                    ev.prevent_default();
                }
            }
        ) {
            Toolbar(model = model, node = toolbar)
            AnalysisNotice(
                program = Signal::derive_local(move || model.program.get().0),
                source = Signal::derive_local(move || model.source.get())
            )
            PcodeNotice(model = model)
            box(
                node_ref = area,
                class = "kl-presentation-area",
                // Both presentations use the same hover card. Moving the pointer away from the item
                // that the card describes hides the card.
                on:pointer_move = move |ev| {
                    hover::moved(model, move_timers.clone(), ev.position.x.0, ev.position.y.0)
                },
                on:pointer_leave = move |_| hover::leave(model, leave_timers.clone())
            ) {
                if move || graph() {
                    GraphPresentation(model = model)
                } else {
                    LinearListing(model = model)
                }
                PreviewCard(model = model, node = area)
            }
        }
    }
}
