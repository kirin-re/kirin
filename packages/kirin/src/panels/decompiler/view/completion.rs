//! Popup of type names under the caret in a declaration draft.

use zgui::prelude::*;

use crate::panels::decompiler::model::Decompiler;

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
    view! {
        if move || model.completion.with(Option::is_some) {
            column(
                class = "kirin-decompiler__completion",
                a11y:role = Role::ListBox,
                a11y:label = tr!("decompiler-type-suggestions"),
                style:left = move || place().map(|rect| format!("{}px", rect.x)),
                style:top = move || place().map(|rect| format!("{}px", rect.y + rect.height + 2.0))
            ) {
                for entry in move || {
                    model.completion.with(|c| {
                        c.as_ref()
                            .map(|c| c.items.iter().cloned().enumerate().collect::<Vec<_>>())
                            .unwrap_or_default()
                    })
                }, key = |entry: &(usize, crate::panels::decompiler::type_completion::Item)| entry.1.name.clone() {
                    row(
                        class = "kirin-decompiler__completion-item",
                        a11y:role = Role::ListBoxOption,
                        attr:data-active = {
                            let index = entry.0;
                            move || {
                                let active = model
                                    .completion
                                    .with(|c| c.as_ref().is_some_and(|c| c.selected == index));
                                Some(active.to_string())
                            }
                        },
                        on:pointer_down = {
                            let index = entry.0;
                            move |cx: &mut EventCx<'_, events::PointerDown>| {
                                cx.prevent_default();
                                model.completion.update(|c| {
                                    if let Some(c) = c {
                                        c.selected = index;
                                    }
                                });
                                model.accept_completion();
                            }
                        }
                    ) {
                        text {{entry.1.name.clone()}}
                        text(class = "kirin-decompiler__completion-detail") {{entry.1.detail.clone()}}
                    }
                }
            }
        }
    }
}
