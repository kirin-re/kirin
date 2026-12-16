//! Popup of type names under the caret in a declaration draft.

use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;

use crate::panels::decompiler::model::Decompiler;
use crate::widgets::type_input::CompletionListProps;

#[component]
pub(crate) fn CompletionPopup(model: Decompiler) -> impl IntoView {
    let place = move || {
        let open = model
            .completion
            .with(|c| c.as_ref().map(|c| c.replaces.start))?;
        model.text_version.track();
        let handle = model.editor.get()?;
        handle.local_point_for_byte(open)
    };
    let items = Signal::derive_local(move || {
        model
            .completion
            .with(|c| c.as_ref().map_or_else(Vec::new, |c| c.items.clone()))
    });
    let chosen = Signal::derive_local(move || {
        model
            .completion
            .with(|c| c.as_ref().map(|c| c.selected))
    });
    let on_pick = UnsyncCallback::new(move |index: usize| {
        model.completion.update(|c| {
            if let Some(c) = c {
                c.selected = index;
            }
        });
        model.accept_completion();
    });
    let on_hover = UnsyncCallback::new(move |index: usize| {
        model.completion.update(|c| {
            if let Some(c) = c {
                c.selected = index;
            }
        });
    });
    view! {
        if move || model.completion.with(Option::is_some) {
            column(
                class = "kirin-type-rows kirin-decompiler__completion",
                a11y:role = Role::ListBox,
                a11y:label = tr!("decompiler-type-suggestions"),
                style:left = move || place().map(|rect| format!("{}px", rect.x)),
                style:top = move || place().map(|rect| format!("{}px", rect.y + rect.height + 2.0))
            ) {
                CompletionList(
                    items = items,
                    chosen = chosen,
                    on_pick = on_pick,
                    on_hover = on_hover
                )
            }
        }
    }
}
