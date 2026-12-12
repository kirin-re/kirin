//! Suggestion list under a type input.
//!
//! A `TypeInput` shows a list of suggestions under its field.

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
    install_stylesheet("kirin-type-completion", include_str!("rows.css"));
    view! {
        AnchoredSurface(
            state = surface,
            role = {Role::ListBox},
            placement = Placement::new(Side::Bottom, Align::Start),
            offset = 2.0,
            dismiss_on_escape = false,
            class = "kirin-type-rows"
        ) {
            RowList(state = state, on_pick = on_pick)
        }
    }
}

#[component]
fn RowList(state: TypeCompletion, on_pick: UnsyncCallback<usize>) -> impl IntoView {
    let count = Signal::derive_local(move || {
        state
            .found
            .with(|f| f.as_ref().map_or(0, |c| c.items.len()))
    });
    let viewport = NodeRef::new();
    // The chosen row is kept in view as Up and Down move past the edge.
    let follow = RenderEffect::new(move |_| {
        if let Some(index) = state.chosen.get() {
            crate::widgets::scroll::reveal_row(viewport, index, ROW);
        }
    });
    on_cleanup_local(move || drop(follow));
    view! {
        VirtualList(
            count = count,
            row_size = ROW,
            label = "Types",
            node_ref = viewport,
            style:height = move || Some(format!("{}px", count.get().min(VISIBLE) as f32 * ROW)),
            row = move |index: usize| view! { CompletionRow(state = state, index = index, on_pick = on_pick) }
        )
    }
}

#[component]
fn CompletionRow(
    state: TypeCompletion,
    index: usize,
    on_pick: UnsyncCallback<usize>,
) -> impl IntoView {
    let item = move || {
        state
            .found
            .with(|f| f.as_ref().and_then(|c| c.items.get(index).cloned()))
    };
    let chosen = move || state.chosen.get() == Some(index);
    view! {
        row(
            class = "kirin-type-row",
            class:chosen = chosen,
            a11y:role = Role::ListBoxOption,
            a11y:selected = chosen,
            on:pointer_down = activate_on_press_keeping_focus(),
            on:pointer_enter = move |_| state.chosen.set(Some(index)),
            on:click = move |_| on_pick.run(index)
        ) {
            text(class = "kirin-type-row-kind") {{move || item().map(|c| c.kind).unwrap_or_default()}}
            text(class = "kirin-type-row-name") {{move || item().map(|c| c.name).unwrap_or_default()}}
            text(class = "kirin-type-row-detail kirin-ellipsis") {{move || item().map(|c| c.detail).unwrap_or_default()}}
        }
    }
}
