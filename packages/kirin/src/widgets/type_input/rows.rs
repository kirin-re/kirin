//! Suggestion list under a type input or inline declaration draft.

use kirin_app::types::complete::Candidate;
use zgui::prelude::*;
use zgui::reactive::{RenderEffect, UnsyncCallback};
use zgui_ui::overlay::{AnchoredSurfaceProps, OverlayState};
use zgui_ui::prelude::*;
use zgui_ui::support::activate_on_press_keeping_focus;
use zgui_ui_primitives::{Align, Placement, Side};

use super::TypeCompletion;

const ROW: f32 = 24.0;
/// Number of rows shown before the list scrolls.
const VISIBLE: usize = 10;

#[component]
pub(super) fn CompletionRows(
    state: TypeCompletion,
    surface: OverlayState,
    on_pick: UnsyncCallback<usize>,
) -> impl IntoView {
    let items = Signal::derive_local(move || {
        state
            .found
            .with(|f| f.as_ref().map_or_else(Vec::new, |c| c.items.clone()))
    });
    let chosen = Signal::derive_local(move || state.chosen.get());
    let on_hover = UnsyncCallback::new(move |index| state.chosen.set(Some(index)));
    view! {
        AnchoredSurface(
            state = surface,
            role = {Role::ListBox},
            placement = Placement::new(Side::Bottom, Align::Start),
            offset = 2.0,
            dismiss_on_escape = false,
            class = "kirin-type-rows"
        ) {
            CompletionList(items = items, chosen = chosen, on_pick = on_pick, on_hover = on_hover)
        }
    }
}

/// Virtualized list of type completion candidates, shared by `TypeInput` and the decompiler popup.
#[component]
pub fn CompletionList(
    #[prop(into)] items: Signal<Vec<Candidate>, LocalStorage>,
    #[prop(into)] chosen: Signal<Option<usize>, LocalStorage>,
    on_pick: UnsyncCallback<usize>,
    on_hover: UnsyncCallback<usize>,
) -> impl IntoView {
    install_stylesheet("kirin-type-completion", include_str!("rows.css"));
    let count = Signal::derive_local(move || items.with(Vec::len));
    let viewport = NodeRef::new();
    // The chosen row is kept in view as Up and Down move past the edge.
    let follow = RenderEffect::new(move |_| {
        if let Some(index) = chosen.get() {
            crate::widgets::scroll::reveal_row(viewport, index, ROW);
        }
    });
    on_cleanup_local(move || drop(follow));
    view! {
        VirtualList(
            count = count,
            row_size = ROW,
            label = tr!("section-types"),
            node_ref = viewport,
            style:height = move || Some(format!("{}px", count.get().min(VISIBLE) as f32 * ROW)),
            row = move |index: usize| {
                view! {
                    CompletionRow(
                        items = items,
                        chosen = chosen,
                        index = index,
                        on_pick = on_pick,
                        on_hover = on_hover
                    )
                }
            }
        )
    }
}

#[component]
fn CompletionRow(
    items: Signal<Vec<Candidate>, LocalStorage>,
    chosen: Signal<Option<usize>, LocalStorage>,
    index: usize,
    on_pick: UnsyncCallback<usize>,
    on_hover: UnsyncCallback<usize>,
) -> impl IntoView {
    let item = move || items.with(|list| list.get(index).cloned());
    let is_chosen = move || chosen.get() == Some(index);
    view! {
        row(
            class = "kirin-type-row",
            class:chosen = is_chosen,
            a11y:role = Role::ListBoxOption,
            a11y:selected = is_chosen,
            on:pointer_down = activate_on_press_keeping_focus(),
            on:pointer_enter = move |_| on_hover.run(index),
            on:click = move |_| on_pick.run(index)
        ) {
            text(class = "kirin-type-row-name") {{move || item().map(|c| c.name).unwrap_or_default()}}
            text(class = "kirin-type-row-detail") {{move || {
                item().map(|c| {
                    if c.detail.is_empty() {
                        c.kind
                    } else {
                        format!("{} · {}", c.kind, c.detail)
                    }
                })
                .unwrap_or_default()
            }}}
        }
    }
}
