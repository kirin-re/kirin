//! Find bar over the decompiled code.

use crate::widgets::icons;
use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;
use zgui::vocab::{Key, NamedKey};
use zgui_ui::prelude::*;

use crate::panels::decompiler::model::Decompiler;
use crate::panels::decompiler::search;
use crate::widgets::controls::ToolButtonProps;
use crate::widgets::search_bar::SearchBarProps;

#[component]
pub(crate) fn FindBar(model: Decompiler) -> impl IntoView {
    let field = NodeRef::new();
    let counts = move || {
        model.text_version.track();
        let query = model.search_query.get();
        let found = search::matches(&model.text(), &query);
        let current = model.selection.with(|(range, _)| range.clone());
        let index = found.iter().position(|range| *range == current);
        (query.is_empty(), found.len(), index)
    };
    let on_key = move |cx: &mut EventCx<'_, events::KeyDown>| match &cx.key {
        Key::Named(NamedKey::Enter) => {
            model.find(!cx.modifiers.shift());
            cx.prevent_default();
            cx.stop_propagation();
        }
        Key::Named(NamedKey::Escape) => {
            model.close_search();
            cx.prevent_default();
            cx.stop_propagation();
        }
        _ => {}
    };
    // Focus moves to the field once the bar is shown.
    let focus = set_timeout(std::time::Duration::ZERO, move || field.focus());
    on_cleanup_local(move || drop(focus));
    view! {
        row(class = "kirin-toolbar kirin-decompiler__find", a11y:role = Role::Search) {
            SearchBar(
                value = model.search_query,
                placeholder = tr!("find-ellipsis"),
                node_ref = field,
                on:key_down:capture = on_key,
                on_change = UnsyncCallback::new(move |_| model.find(true))
            )
            text(class = "kirin-decompiler__find-count") {{move || {
                let (empty, total, index) = counts();
                match (empty, total, index) {
                    (true, _, _) => String::new(),
                    (false, 0, _) => tr!("no-results"),
                    (false, total, Some(index)) => tr!("decompiler-match-position", index = index + 1, total = total),
                    (false, total, None) => tr!("decompiler-matches-found", total = total),
                }
            }}}
            ButtonGroup {
                ToolButton(
                    icon = icons::CHEVRON_UP,
                    label = tr!("decompiler-previous-match"),
                    tooltip = tr!("label-with-shortcut", label = tr!("decompiler-previous-match"), shortcut = "Shift+Enter"),
                    on_click = UnsyncCallback::new(move |_| model.find(false))
                )
                ToolButton(
                    icon = icons::CHEVRON_DOWN,
                    label = tr!("decompiler-next-match"),
                    tooltip = tr!("label-with-shortcut", label = tr!("decompiler-next-match"), shortcut = "Enter"),
                    on_click = UnsyncCallback::new(move |_| model.find(true))
                )
            }
            ToolButton(
                icon = icons::X,
                label = tr!("decompiler-close-search"),
                tooltip = tr!("label-with-shortcut", label = tr!("decompiler-close-search"), shortcut = "Esc"),
                on_click = UnsyncCallback::new(move |_| model.close_search())
            )
        }
    }
}
