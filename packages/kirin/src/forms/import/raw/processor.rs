//! Processor step of the raw-import wizard.
//!
//! On the first step of the raw-import wizard, the user chooses the processor for the file. On
//! targets such as ARM, the user also chooses the instruction set.

use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;
use zgui_ui::prelude::*;

use super::wizard::Wizard;
use crate::widgets::controls::SegmentedProps;
use crate::widgets::filter::FilterProps;
use crate::widgets::scroll::follow_row;

const ROW: f32 = 28.0;

#[component]
pub fn ProcessorStep(wizard: Wizard, search_ref: NodeRef) -> impl IntoView {
    let port = NodeRef::new();
    let count = Signal::derive_local(move || wizard.matches.with(Vec::len));
    follow_row(port, ROW, wizard.reveal, move || {
        let target = wizard.target.get_untracked()?;
        wizard
            .matches
            .with_untracked(|m| m.iter().position(|&i| i == target))
    });
    let searched = UnsyncCallback::new(move |query: String| wizard.searched(&query));
    let choose_mode = UnsyncCallback::new(move |mode: usize| {
        wizard.mode.set(mode);
        wizard.error.set(None);
    });
    let empty = move || {
        if wizard.loading.get() {
            "Listing processors…"
        } else if wizard.targets.with(|targets| targets.all().is_empty()) {
            "The engine offers no processors."
        } else {
            "No processor matches this search."
        }
    };
    view! {
        column(class = "ki-wizard__step") {
            Filter(
                value = wizard.search,
                on_change = searched,
                placeholder = "Search by name or language ID…",
                node_ref = search_ref
            )
            box(class = "ki-panel") {
                if move || count.get() == 0 {
                    text(class = "kirin-hint ki-list-empty") {{empty}}
                } else {
                    VirtualList(
                        count = count,
                        row_size = ROW,
                        label = "Processors",
                        node_ref = port,
                        class = "ki-pick-list",
                        row = move |row: usize| view! { TargetRow(wizard, row) }
                    )
                }
            }
            if move || wizard.has_modes() {
                row(class = "ki-mode-row") {
                    text(class = "ki-label") {"Instruction set"}
                    Segmented(
                        labels = vec!["Automatic", "ARM", "Thumb"],
                        selected = wizard.mode,
                        on_select = choose_mode,
                        label = "Instruction set"
                    )
                }
                text(class = "kirin-hint") {
                    "The default mode. Automatic reads the first code. Analysis finds each function's own mode either way."
                }
            } else {}
        }
    }
}

#[component]
fn TargetRow(wizard: Wizard, row: usize) -> impl IntoView {
    let index = move || wizard.matches.with(|m| m.get(row).copied());
    let parts = move || {
        index()
            .map(|i| {
                wizard.targets.with(|targets| {
                    let target = &targets.all()[i];
                    let deprecated = if target.deprecated {
                        " (deprecated)"
                    } else {
                        ""
                    };
                    (
                        target.description.clone(),
                        format!("{}{deprecated}", target.language()),
                    )
                })
            })
            .unwrap_or_default()
    };
    let selected = move || index().is_some_and(|i| wizard.target.get() == Some(i));
    let index_untracked = move || wizard.matches.with_untracked(|m| m.get(row).copied());
    view! {
        control(
            class = "kirin-list-row ki-pick-row",
            attr:data-selected = move || selected().then(String::new),
            tabindex = {Focus::Programmatic},
            a11y:role = {Role::ListItem},
            a11y:selected = selected,
            on:click = move |_| {
                if let Some(i) = index_untracked() {
                    wizard.choose(i);
                }
            },
            on:double_click = move |_| {
                if let Some(i) = index_untracked() {
                    wizard.choose(i);
                    wizard.next();
                }
            }
        ) {
            text(class = "ki-pick-row__name kirin-ellipsis") {{move || parts().0}}
            text(class = "ki-pick-row__id kirin-mono") {{move || parts().1}}
        }
    }
}
