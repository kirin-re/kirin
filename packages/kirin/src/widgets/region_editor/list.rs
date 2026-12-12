//! List of regions in the region editor.
//!
//! The region editor lists the regions one per row under a header that counts them.

use zgui::prelude::*;
use zgui_ui::prelude::*;

use super::chips::PermissionLettersProps;
use super::detail::Action;
use super::form::Page;
use super::model::RegionEditor;
use crate::widgets::scroll::follow_row;
use crate::widgets::{IconProps, icons};

const ROW: f32 = 44.0;

/// Shows the regions of `editor` in a virtual list with a header and a context menu per row.
#[component]
pub fn RegionList(editor: RegionEditor) -> impl IntoView {
    let port = NodeRef::new();
    // Row whose context menu is open.
    let menu = RwSignal::new_local(None::<usize>);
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
            ContextMenu {
                ContextMenuTrigger(class = "ki-region-list__menu-area") {
                    VirtualList(
                        count = count,
                        row_size = ROW,
                        label = "Memory regions",
                        node_ref = port,
                        class = "ki-region-list__rows",
                        row = move |index: usize| view! { RegionRow(editor, index, menu) }
                    )
                }
                ContextMenuContent {
                    {move || menu.get().map(|index| view! { RegionMenu(editor, index) }.into_view())}
                }
            }
        }
    }
}

/// Shows the row of the region at `index`.
#[component]
fn RegionRow(
    editor: RegionEditor,
    index: usize,
    menu: RwSignal<Option<usize>, LocalStorage>,
) -> impl IntoView {
    let selected = move || editor.selected.get() == Some(index);
    let disabled = move || (editor.busy.get() || editor.editing()) && !selected();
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
        control(
            class = "kirin-list-row ki-region-row",
            attr:data-selected = move || selected().then(String::new),
            tabindex = {Focus::Programmatic},
            a11y:role = {Role::ListItem},
            a11y:selected = selected,
            a11y:disabled = disabled,
            // Selecting does nothing while a page is open or the host is busy.
            on:click = move |_| editor.select(index),
            // A right click selects the row too so that its menu acts on it.
            on:pointer_down = move |ev| {
                if ev.button == Some(PointerButton::Secondary) {
                    editor.select(index);
                    menu.set(Some(index));
                }
            }
        ) {
            row(class = "ki-region-row__top") {
                text(class = "ki-region-row__name kirin-ellipsis") {{label}}
                {move || block().map(|b| view! { PermissionLetters(flags = [b.readable, b.writable, b.executable]) }.into_view())}
            }
            text(class = "ki-region-row__span kirin-mono kirin-ellipsis") {{move || span().unwrap_or_default()}}
        }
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
