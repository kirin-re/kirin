//! The list of regions, one row each, under a header that counts them.

use zgui::prelude::*;
use zgui_ui::prelude::*;

use super::chips::PermissionLettersProps;
use super::form::Page;
use super::model::RegionEditor;
use crate::widgets::scroll::follow_row;
use crate::widgets::{IconProps, icons};

const ROW: f32 = 44.0;

#[component]
pub fn RegionList(editor: RegionEditor) -> impl IntoView {
    let port = NodeRef::new();
    let count = Signal::derive_local(move || editor.layout.with(|l| l.blocks.len()));
    follow_row(port, ROW, editor.reveal, move || {
        editor.selected.get_untracked()
    });
    let locked = move || editor.busy.get() || editor.editing();
    let header = move || match count.get() {
        1 => "1 region".to_owned(),
        n => format!("{n} regions"),
    };
    view! {
        column(class = "ki-region-list") {
            row(class = "ki-region-list__head") {
                text(class = "ki-region-list__count") {{header}}
                if move || editor.options.structure {
                    Button(
                        variant = ButtonVariant::Ghost,
                        size = ButtonSize::Sm,
                        disabled = Signal::derive_local(move || !editor.ready.get() || locked()),
                        on:click = move |_| editor.open(Page::Create)
                    ) {
                        Icon(icon = icons::PLUS)
                        "New region"
                    }
                } else {}
            }
            VirtualList(
                count = count,
                row_size = ROW,
                label = "Memory regions",
                node_ref = port,
                class = "ki-region-list__rows",
                row = move |index: usize| view! { RegionRow(editor, index) }
            )
        }
    }
}

#[component]
fn RegionRow(editor: RegionEditor, index: usize) -> impl IntoView {
    let selected = move || editor.selected.get() == Some(index);
    let disabled = move || (editor.busy.get() || editor.editing()) && !selected();
    let label = move || {
        editor
            .overview
            .with(|o| o.labels.get(index).cloned())
            .unwrap_or_default()
    };
    let block = move || editor.layout.with(|l| l.blocks.get(index).cloned());
    // Address spaces are named only when the map has more than one.
    let span = move || {
        let primary = editor.primary();
        editor.layout.with(|l| {
            let spaces = l.blocks.iter().any(|b| b.space != primary);
            let block = l.blocks.get(index)?;
            let end = block.end().unwrap_or(block.start);
            Some(if spaces {
                format!("{}:{:x}–{:x}", block.space, block.start, end)
            } else {
                format!("{:x}–{:x}", block.start, end)
            })
        })
    };
    view! {
        control(
            class = "kirin-list-row ki-region-row",
            attr:data-selected = move || selected().then(String::new),
            tabindex = {Focus::Programmatic},
            a11y:role = {Role::ListItem},
            a11y:selected = selected,
            a11y:disabled = disabled,
            // Selecting waits while a page is open or the host is busy.
            on:click = move |_| editor.select(index)
        ) {
            row(class = "ki-region-row__top") {
                text(class = "ki-region-row__name kirin-ellipsis") {{label}}
                {move || block().map(|b| view! { PermissionLetters(flags = [b.readable, b.writable, b.executable]) }.into_view())}
            }
            text(class = "ki-region-row__span kirin-mono kirin-ellipsis") {{move || span().unwrap_or_default()}}
        }
    }
}
