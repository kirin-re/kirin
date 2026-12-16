//! Declarative UI tree renderer shared by RFC 0011 extension panels.
//!
//! Adapts a validated [`ViewTree`] onto Kirin's own shared widgets (`widgets::table`,
//! `widgets::panel_state`, and `extensions::fields`) so extension panels share the exact same
//! virtualized tables, empty/loading states, and input controls as Kirin's built-in panels.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use kirin_app::context::ProgramContext;
use kirin_app::extensions::{
    AddressLink, ButtonStyle, NodeKind, PanelEvent, TableCell, TableNode, TableRow, TableSort,
    TextStyle, TreeNode, ViewTree,
};
use zgui::prelude::*;
use zgui::reactive::{RenderEffect, on_cleanup_local};
use zgui_ui::prelude::*;

use super::fields::{
    render_checkbox, render_number_input, render_select, render_text_input,
};
use crate::widgets::icons;
use crate::widgets::panel_state::{
    EmptyStateProps, LoadingProps, NoticeProps, Tone as PanelTone,
};
use crate::widgets::table::{Column, Sort, TableProps, TableState};

/// Default column width in CSS pixels for extension table columns.
const DEFAULT_COLUMN_WIDTH: f32 = 160.;

/// Minimum rows fetched per virtualized table window request.
pub const TABLE_PAGE_SIZE: u32 = 50;

/// Cached visible window of rows for one virtualized table keyed by its node key.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TableWindow {
    pub start: u32,
    pub sort: Option<TableSort>,
    pub rows: Vec<TableRow>,
    pub generation: u64,
}

/// Callbacks and persistent client-side state passed into [`render_tree`].
#[derive(Clone)]
pub struct UiCallbacks {
    /// Sends a [`PanelEvent`] to the extension's resident host.
    pub on_event: Rc<dyn Fn(PanelEvent)>,
    /// Requests rows `[start, start + count)` for virtualized table `key`.
    pub on_rows: Rc<dyn Fn(String, u32, u32, Option<TableSort>)>,
    /// Navigates the active program view to `address`.
    pub on_navigate: Rc<dyn Fn(u64)>,
    /// Current program context (used for Kirin's native address context menu on table rows).
    pub context: Option<ProgramContext>,
    /// Expanded tree item keys preserved across view-tree updates.
    pub expanded_trees: RwSignal<HashSet<String>, LocalStorage>,
    /// Cached visible row windows per table key.
    pub table_windows: RwSignal<HashMap<String, TableWindow>, LocalStorage>,
}

/// Renders a validated [`ViewTree`] into a `zgui` [`AnyView`].
pub fn render_tree(tree: &ViewTree, cb: &UiCallbacks) -> AnyView {
    install_stylesheet("kirin-ext-ui", include_str!("ui.css"));
    let body = render_node(tree, tree.root as usize, cb);
    AnyView::new(view! {
        column(class = "kirin-ext-ui") {
            {body}
        }
    })
}

fn render_node(tree: &ViewTree, index: usize, cb: &UiCallbacks) -> AnyView {
    let Some(node) = tree.nodes.get(index) else {
        return AnyView::new(view! { text {} });
    };
    let node_key = node.key.clone().unwrap_or_else(|| format!("node-{index}"));
    match &node.kind {
        NodeKind::Column(children) => {
            let views: Vec<AnyView> = children
                .iter()
                .map(|&child| render_node(tree, child as usize, cb))
                .collect();
            AnyView::new(view! {
                column(class = "kirin-ext-ui__column") {
                    {views}
                }
            })
        }
        NodeKind::Row(children) => {
            let views: Vec<AnyView> = children
                .iter()
                .map(|&child| render_node(tree, child as usize, cb))
                .collect();
            AnyView::new(view! {
                row(class = "kirin-ext-ui__row") {
                    {views}
                }
            })
        }
        NodeKind::Heading(title) => {
            let title = title.clone();
            AnyView::new(view! {
                text(class = "kirin-ext-ui__heading") {{title}}
            })
        }
        NodeKind::Text(t) => {
            let class = match t.style {
                TextStyle::Normal => "kirin-ext-ui__text",
                TextStyle::Muted => "kirin-ext-ui__text--muted",
                TextStyle::Monospace => "kirin-ext-ui__text--mono",
                TextStyle::Error => "kirin-ext-ui__text--error",
            };
            let text = t.text.clone();
            AnyView::new(view! {
                text(class = class) {{text}}
            })
        }
        NodeKind::AddressLink(link) => render_address_link(link, cb),
        NodeKind::Table(table) => render_table(node_key, table, cb),
        NodeKind::Tree(tree_node) => render_tree_widget(tree_node, cb),
        NodeKind::Button(button) => {
            let variant = match button.style {
                ButtonStyle::Normal => ButtonVariant::Outline,
                ButtonStyle::Primary => ButtonVariant::Default,
                ButtonStyle::Destructive => ButtonVariant::Destructive,
            };
            let label = button.label.clone();
            let disabled = button.disabled;
            let on_event = Rc::clone(&cb.on_event);
            let key = node_key;
            AnyView::new(view! {
                Button(
                    variant = variant,
                    size = ButtonSize::Sm,
                    disabled = disabled,
                    on:click = move |_: &mut EventCx<'_, events::Click>| {
                        on_event(PanelEvent::Button(key.clone()));
                    }
                ) {{label}}
            })
        }
        NodeKind::TextField(field) => {
            let sig = RwSignal::new_local(field.value.clone());
            let aria_label = field.label.clone().unwrap_or_else(|| node_key.clone());
            let placeholder = field.placeholder.clone().unwrap_or_default();
            let on_event = Rc::clone(&cb.on_event);
            let key = node_key;
            render_text_input(
                sig,
                field.label.clone(),
                aria_label,
                placeholder,
                None,
                false,
                Some(UnsyncCallback::new(move |value: String| {
                    on_event(PanelEvent::TextChanged {
                        key: key.clone(),
                        value,
                    });
                })),
            )
        }
        NodeKind::NumberField(field) => {
            let sig = RwSignal::new_local(field.value.to_string());
            let aria_label = field.label.clone().unwrap_or_else(|| node_key.clone());
            let on_event = Rc::clone(&cb.on_event);
            let key = node_key;
            render_number_input(
                sig,
                field.label.clone(),
                aria_label,
                None,
                field.min,
                field.max,
                false,
                Some(UnsyncCallback::new(move |value: i64| {
                    on_event(PanelEvent::NumberChanged {
                        key: key.clone(),
                        value,
                    });
                })),
            )
        }
        NodeKind::CheckBox(cb_node) => {
            let sig = RwSignal::new_local(cb_node.checked);
            let on_event = Rc::clone(&cb.on_event);
            let key = node_key;
            render_checkbox(
                sig,
                cb_node.label.clone(),
                None,
                Some(UnsyncCallback::new(move |checked: bool| {
                    on_event(PanelEvent::CheckboxChanged {
                        key: key.clone(),
                        checked,
                    });
                })),
            )
        }
        NodeKind::Select(sel) => {
            let initial = if sel.options.iter().any(|o| o.value == sel.value) {
                sel.value.clone()
            } else {
                sel.options
                    .first()
                    .map(|o| o.value.clone())
                    .unwrap_or_default()
            };
            let sig = RwSignal::new_local(initial);
            let aria_label = sel.label.clone().unwrap_or_else(|| node_key.clone());
            let on_event = Rc::clone(&cb.on_event);
            let key = node_key;
            render_select(
                sig,
                sel.label.clone(),
                aria_label,
                None,
                sel.options.clone(),
                Some(UnsyncCallback::new(move |value: String| {
                    on_event(PanelEvent::ChoiceChanged {
                        key: key.clone(),
                        value,
                    });
                })),
            )
        }
        NodeKind::Code(source) => {
            let source = source.clone();
            AnyView::new(view! {
                column(class = "kirin-ext-ui__code") {
                    text(class = "kirin-ext-ui__text--mono") {{source}}
                }
            })
        }
        NodeKind::EmptyState(empty) => {
            let title = Signal::stored_local(empty.title.clone());
            let detail = empty
                .description
                .clone()
                .map(Signal::stored_local);
            match detail {
                Some(detail) => AnyView::new(view! {
                    EmptyState(icon = icons::INBOX, title = title, detail = detail)
                }),
                None => AnyView::new(view! {
                    EmptyState(icon = icons::INBOX, title = title)
                }),
            }
        }
        NodeKind::Progress(prog) => {
            if let Some(pct) = prog
                .done
                .min(prog.total)
                .saturating_mul(100)
                .checked_div(prog.total)
            {
                let text = if prog.message.is_empty() {
                    format!("{pct}% ({}/{})", prog.done, prog.total)
                } else {
                    format!("{} ({pct}%)", prog.message)
                };
                AnyView::new(view! {
                    Notice(text = Signal::stored_local(text), tone = PanelTone::Neutral, busy = true)
                })
            } else {
                let title = Signal::stored_local(if prog.message.is_empty() {
                    tr!("extension-panel-loading")
                } else {
                    prog.message.clone()
                });
                AnyView::new(view! {
                    Loading(title = title)
                })
            }
        }
    }
}

fn render_address_link(link: &AddressLink, cb: &UiCallbacks) -> AnyView {
    let addr = link.address;
    let label = format_address(link);
    let on_navigate = Rc::clone(&cb.on_navigate);
    AnyView::new(view! {
        text(
            class = "kirin-ext-ui__address",
            on:click = move |_: &mut EventCx<'_, events::Click>| on_navigate(addr)
        ) {{label}}
    })
}

fn render_table(key: String, table: &TableNode, cb: &UiCallbacks) -> AnyView {
    let columns: Vec<Column> = table
        .columns
        .iter()
        .map(|col| Column {
            label: col.label.clone(),
            width: DEFAULT_COLUMN_WIDTH,
        })
        .collect();
    let sortable_flags: Vec<bool> = table.columns.iter().map(|c| c.sortable).collect();
    let row_count = table.row_count as usize;
    let state = TableState::new(&columns);
    if let Some(sort) = table.sort {
        state.sort.set(Some((
            sort.column as usize,
            if sort.descending {
                Sort::Descending
            } else {
                Sort::Ascending
            },
        )));
    }

    let table_windows = cb.table_windows;
    let on_rows_win = Rc::clone(&cb.on_rows);
    let on_rows_sort = Rc::clone(&cb.on_rows);
    let key_win = key.clone();
    let key_sort = key.clone();
    let key_cell = key.clone();
    let key_menu = key.clone();
    let key_act = key.clone();
    let key_gen = key.clone();
    let default_sort = table.sort;

    // Fetch visible rows when the virtualized table viewport shifts.
    let sortable_for_window = sortable_flags.clone();
    let on_window = UnsyncCallback::new(move |(start, count): (usize, usize)| {
        if row_count == 0 {
            return;
        }
        let fetch_count = (count as u32).max(TABLE_PAGE_SIZE).min(
            (row_count as u32).saturating_sub(start as u32),
        );
        if fetch_count == 0 {
            return;
        }
        let sort = table_sort_from_state(state.sort.get_untracked(), &sortable_for_window, default_sort);
        on_rows_win(key_win.clone(), start as u32, fetch_count, sort);
    });

    // Re-fetch from row 0 when the user clicks a sortable column heading.
    let last_sort = StoredValue::new_local(state.sort.get_untracked());
    let sort_effect = RenderEffect::new(move |_| {
        let current = state.sort.get();
        if last_sort.try_get_value().flatten() == current {
            return;
        }
        last_sort.set_value(current);
        let sort = table_sort_from_state(current, &sortable_flags, default_sort);
        let count = (row_count as u32).min(TABLE_PAGE_SIZE);
        if count > 0 {
            on_rows_sort(key_sort.clone(), 0, count, sort);
        }
    });
    on_cleanup_local(move || drop(sort_effect));

    // Kick off initial fetch if nothing is cached yet.
    if row_count > 0 && table_windows.with_untracked(|m| !m.contains_key(&key)) {
        (cb.on_rows)(
            key.clone(),
            0,
            (row_count as u32).min(TABLE_PAGE_SIZE),
            default_sort,
        );
    }

    let generation = Signal::derive_local(move || {
        table_windows.with(|m| m.get(&key_gen).map_or(0, |w| w.generation))
    });
    let count = Signal::stored_local(row_count);
    let empty = Signal::stored_local(Some((
        icons::INBOX,
        tr!("extension-panel-rows-empty"),
        String::new(),
    )));

    let cb_cell = cb.clone();
    let cell: crate::widgets::table::Cell = Rc::new(move |row_idx, col_idx| {
        let cell_value = table_windows.with_untracked(|m| {
            let win = m.get(&key_cell)?;
            let rel = row_idx.checked_sub(win.start as usize)?;
            win.rows.get(rel)?.cells.get(col_idx).cloned()
        });
        match cell_value {
            Some(TableCell::Text(t)) => AnyView::new(view! {
                text(class = "kirin-table__td") {{t}}
            }),
            Some(TableCell::AddressLink(link)) => {
                let link_view = render_address_link(&link, &cb_cell);
                AnyView::new(view! {
                    row(class = "kirin-table__td") {
                        {link_view}
                    }
                })
            }
            None => AnyView::new(view! {
                text(class = "kirin-table__td") {""}
            }),
        }
    });

    let ctx_for_menu = cb.context.clone();
    let menu: crate::widgets::table::Menu = Rc::new(move |row_idx| {
        let ctx = ctx_for_menu.clone()?;
        let addr = row_address(&table_windows, &key_menu, row_idx)?;
        Some((ctx, addr))
    });

    let on_nav_activate = Rc::clone(&cb.on_navigate);
    let on_activate = UnsyncCallback::new(move |row_idx: usize| {
        if let Some(addr) = row_address(&table_windows, &key_act, row_idx) {
            on_nav_activate(addr);
        }
    });

    AnyView::new(view! {
        box(class = "kirin-ext-ui__table-wrap") {
            Table(
                state = state,
                columns = columns,
                count = count,
                generation = generation,
                cell = cell,
                menu = menu,
                empty = empty,
                on_activate = on_activate,
                on_window = on_window,
                label = key
            )
        }
    })
}

fn row_address(
    table_windows: &RwSignal<HashMap<String, TableWindow>, LocalStorage>,
    key: &str,
    row_idx: usize,
) -> Option<u64> {
    table_windows.with_untracked(|m| {
        let win = m.get(key)?;
        let rel = row_idx.checked_sub(win.start as usize)?;
        win.rows.get(rel)?.cells.iter().find_map(|c| match c {
            TableCell::AddressLink(link) => Some(link.address),
            TableCell::Text(_) => None,
        })
    })
}

fn table_sort_from_state(
    sort: Option<(usize, Sort)>,
    sortable: &[bool],
    fallback: Option<TableSort>,
) -> Option<TableSort> {
    match sort {
        Some((col, dir)) if sortable.get(col).copied().unwrap_or(false) => Some(TableSort {
            column: col as u32,
            descending: matches!(dir, Sort::Descending),
        }),
        _ => fallback,
    }
}

fn render_tree_widget(tree: &TreeNode, cb: &UiCallbacks) -> AnyView {
    let tree = tree.clone();
    let expanded = cb.expanded_trees;
    let on_navigate = Rc::clone(&cb.on_navigate);
    AnyView::new(view! {
        column(class = "kirin-ext-ui__tree") {
            {move || {
                let mut rows = Vec::new();
                for &root in &tree.roots {
                    collect_tree_rows(&tree, root as usize, 0, expanded, &on_navigate, &mut rows);
                }
                AnyView::new(view! {
                    column(class = "kirin-ext-ui__tree") {
                        {rows}
                    }
                })
            }}
        }
    })
}

fn collect_tree_rows(
    tree: &TreeNode,
    index: usize,
    depth: usize,
    expanded: RwSignal<HashSet<String>, LocalStorage>,
    on_navigate: &Rc<dyn Fn(u64)>,
    out: &mut Vec<AnyView>,
) {
    let Some(item) = tree.items.get(index) else {
        return;
    };
    let has_children = !item.children.is_empty();
    let is_open = has_children && expanded.with(|set| set.contains(&item.key));
    let indent = "  ".repeat(depth);
    let glyph = if !has_children {
        " "
    } else if is_open {
        "▾"
    } else {
        "▸"
    };
    let toggle_text = format!("{indent}{glyph}");
    let key = item.key.clone();
    let label = item.label.clone();
    let detail_view = item.detail.clone().map(|d| {
        view! { text(class = "kirin-ext-ui__text--muted") {{d}} }.into_view()
    });
    let addr_view = item.address.map(|addr| {
        let on_nav = Rc::clone(on_navigate);
        let text = format!("0x{addr:x}");
        view! {
            text(
                class = "kirin-ext-ui__address",
                on:click = move |_: &mut EventCx<'_, events::Click>| on_nav(addr)
            ) {{text}}
        }
        .into_view()
    });
    let on_toggle = move |_: &mut EventCx<'_, events::Click>| {
        if has_children {
            expanded.update(|set| {
                if !set.remove(&key) {
                    set.insert(key.clone());
                }
            });
        }
    };
    out.push(AnyView::new(view! {
        row(class = "kirin-ext-ui__tree-row") {
            text(class = "kirin-ext-ui__tree-toggle", on:click = on_toggle) {{toggle_text}}
            text(class = "kirin-ext-ui__text") {{label}}
            {detail_view}
            {addr_view}
        }
    }));

    if is_open {
        for &child in &item.children {
            collect_tree_rows(tree, child as usize, depth + 1, expanded, on_navigate, out);
        }
    }
}

/// Formats an [`AddressLink`] for display.
pub(crate) fn format_address(link: &AddressLink) -> String {
    match &link.label {
        Some(label) if !label.is_empty() => format!("{label} (0x{:x})", link.address),
        _ => format!("0x{:x}", link.address),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_address_uses_label_when_present() {
        assert_eq!(
            format_address(&AddressLink {
                address: 0x401000,
                label: None,
            }),
            "0x401000"
        );
        assert_eq!(
            format_address(&AddressLink {
                address: 0x401000,
                label: Some("main".into()),
            }),
            "main (0x401000)"
        );
    }

    #[test]
    fn table_sort_from_state_respects_sortable_flags() {
        let sortable = [true, false];
        assert_eq!(
            table_sort_from_state(Some((0, Sort::Descending)), &sortable, None),
            Some(TableSort {
                column: 0,
                descending: true
            })
        );
        // Non-sortable column falls back to the previous/default sort.
        let fallback = Some(TableSort {
            column: 0,
            descending: false,
        });
        assert_eq!(
            table_sort_from_state(Some((1, Sort::Ascending)), &sortable, fallback),
            fallback
        );
    }
}
