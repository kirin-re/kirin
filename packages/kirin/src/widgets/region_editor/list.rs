//! List of regions in the region editor under a header that counts them.

use std::rc::Rc;

use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;
use zgui_ui::prelude::*;

use super::chips::PermissionLettersProps;
use super::detail::Action;
use super::form::Page;
use super::model::RegionEditor;
use crate::widgets::master_list::{MasterListProps, RowView};
use crate::widgets::{IconProps, icons};

const ROW: f32 = 44.0;

/// Shows the regions of `editor` in a list whose header counts them.
///
/// The children go at the end of the header, after New region.
#[component]
pub fn RegionList(editor: RegionEditor, children: Children) -> impl IntoView {
    let count = Signal::derive_local(move || editor.layout.with(|l| l.blocks.len()));
    let locked = move || editor.busy.get() || editor.editing();
    let row: RowView = Rc::new(move |index| AnyView::new(view! { RegionRow(editor, index) }));
    let menu: RowView = Rc::new(move |index| AnyView::new(view! { RegionMenu(editor, index) }));
    view! {
        MasterList(
            summary = Signal::derive_local(move || tr!("region-count", count = count.get())),
            count = count,
            row_size = ROW,
            row_class = "ki-region-row",
            label = tr!("panel-memory-regions"),
            selected = Signal::derive_local(move || editor.selected.get()),
            reveal = editor.reveal,
            locked = Signal::derive_local(locked),
            // Selecting does nothing while a page is open or the host is busy.
            on_select = UnsyncCallback::new(move |index| editor.select(index)),
            row = row,
            menu = menu
        ) {
            if move || editor.options.structure {
                Button(
                    variant = ButtonVariant::Ghost,
                    size = ButtonSize::Sm,
                    disabled = Signal::derive_local(move || !editor.ready.get() || locked()),
                    on:click = move |_| editor.open(Page::Create)
                ) {
                    Icon(icon = icons::PLUS) {}
                    {{tr!("region-new")}}
                }
            } else {}
            {children.into_view_once()}
        }
    }
}

/// Shows the name, permissions, and address range of the region at `index`.
#[component]
fn RegionRow(editor: RegionEditor, index: usize) -> impl IntoView {
    let label = move || {
        editor
            .overview
            .with(|o| o.labels.get(index).cloned())
            .unwrap_or_default()
    };
    let block = move || editor.layout.with(|l| l.blocks.get(index).cloned());
    // Address spaces are named only when some region is outside the primary space.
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
        row(class = "ki-region-row__top") {
            text(class = "ki-region-row__name kirin-ellipsis") {{label}}
            {move || block().map(|b| view! { PermissionLetters(flags = [b.readable, b.writable, b.executable]) }.into_view())}
        }
        text(class = "ki-region-row__span kirin-mono kirin-ellipsis") {{move || span().unwrap_or_default()}}
    }
}

/// Returns the context menu items for row `index`.
///
/// The actions apply to the selected region, so they are disabled unless row `index` is the
/// selected one.
#[component]
fn RegionMenu(editor: RegionEditor, index: usize) -> impl IntoView {
    let mut items = Vec::new();
    for &action in Action::offered(editor) {
        if action == Action::Remove {
            items.push(AnyView::new(view! { MenuSeparator() }));
        }
        let enabled = move || action.enabled(editor) && editor.selected.get() == Some(index);
        items.push(AnyView::new(view! {
            MenuItem(
                destructive = action == Action::Remove,
                disabled = Signal::derive_local(move || !enabled()),
                on_select = UnsyncCallback::new(move |()| action.run(editor))
            ) {{action.label()}}
        }));
    }
    items
}
