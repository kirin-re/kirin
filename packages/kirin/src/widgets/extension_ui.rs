//! Declarative UI tree renderer shared by RFC 0011 extension panels.
//!
//! Renders a validated [`ViewTree`] using Kirin's `zgui-ui` widgets and theme tokens, preserving
//! stateful expansion, table windows, and input focus across tree updates by node key.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use kirin_app::extensions::{
    AddressLink, ButtonStyle, NodeKind, PanelEvent, TableCell, TableNode, TableRow, TableSort,
    TextStyle, TreeNode, ViewTree,
};
use zgui::prelude::*;
use zgui_ui::prelude::*;

/// Default number of rows fetched per virtualized table page.
pub const TABLE_PAGE_SIZE: u32 = 50;

/// Cached visible window of rows for one virtualized table keyed by its node key.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TableWindow {
    pub start: u32,
    pub sort: Option<TableSort>,
    pub rows: Vec<TableRow>,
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
    /// Expanded tree item keys preserved across view-tree updates.
    pub expanded_trees: RwSignal<HashSet<String>, LocalStorage>,
    /// Cached visible row windows per table key.
    pub table_windows: RwSignal<HashMap<String, TableWindow>, LocalStorage>,
}

/// Renders a validated [`ViewTree`] into a `zgui` [`AnyView`].
pub fn render_tree(tree: &ViewTree, cb: &UiCallbacks) -> AnyView {
    install_stylesheet("kirin-ext-ui", include_str!("extension_ui.css"));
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
            let label_view = field.label.clone().map(|l| {
                view! { text(class = "kirin-ext-ui__label") {{l}} }.into_view()
            });
            let aria_label = field.label.clone().unwrap_or_else(|| node_key.clone());
            let placeholder = field.placeholder.clone().unwrap_or_default();
            let on_event = Rc::clone(&cb.on_event);
            let key = node_key;
            AnyView::new(view! {
                column(class = "kirin-ext-ui__field") {
                    {label_view}
                    column {
                        Input(
                            value = sig,
                            placeholder = placeholder,
                            label = aria_label,
                            on_change = UnsyncCallback::new(move |val: String| {
                                on_event(PanelEvent::TextChanged {
                                    key: key.clone(),
                                    value: val,
                                });
                            })
                        )
                    }
                }
            })
        }
        NodeKind::NumberField(field) => {
            let sig = RwSignal::new_local(field.value.to_string());
            let label_view = field.label.clone().map(|l| {
                view! { text(class = "kirin-ext-ui__label") {{l}} }.into_view()
            });
            let aria_label = field.label.clone().unwrap_or_else(|| node_key.clone());
            let min = field.min;
            let max = field.max;
            let on_event = Rc::clone(&cb.on_event);
            let key = node_key;
            AnyView::new(view! {
                column(class = "kirin-ext-ui__field") {
                    {label_view}
                    column {
                        Input(
                            value = sig,
                            label = aria_label,
                            on_change = UnsyncCallback::new(move |raw: String| {
                                if let Ok(v) = raw.trim().parse::<i64>()
                                    && min.is_none_or(|m| v >= m)
                                    && max.is_none_or(|m| v <= m)
                                {
                                    on_event(PanelEvent::NumberChanged {
                                        key: key.clone(),
                                        value: v,
                                    });
                                }
                            })
                        )
                    }
                }
            })
        }
        NodeKind::CheckBox(cb_node) => {
            let sig = RwSignal::new_local(cb_node.checked);
            let on_event = Rc::clone(&cb.on_event);
            let key = node_key;
            let checked = Binding::controlled(
                Signal::derive_local(move || if sig.get() { Checked::Yes } else { Checked::No }),
                move |state: Checked| {
                    let next = state.is_checked();
                    sig.set(next);
                    on_event(PanelEvent::CheckboxChanged {
                        key: key.clone(),
                        checked: next,
                    });
                },
            );
            let label = cb_node.label.clone();
            AnyView::new(view! {
                row(class = "kirin-ext-ui__checkbox-row") {
                    Checkbox(checked = checked)
                    text(class = "kirin-ext-ui__label") {{label}}
                }
            })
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
            let options = StoredValue::new_local(sel.options.clone());
            let label_view = sel.label.clone().map(|l| {
                view! { text(class = "kirin-ext-ui__label") {{l}} }.into_view()
            });
            let aria_label = sel.label.clone().unwrap_or_else(|| node_key.clone());
            let on_event = Rc::clone(&cb.on_event);
            let key = node_key;
            let value_binding = Binding::controlled(
                Signal::derive_local(move || sig.get()),
                move |next: String| {
                    sig.set(next.clone());
                    on_event(PanelEvent::ChoiceChanged {
                        key: key.clone(),
                        value: next,
                    });
                },
            );
            AnyView::new(view! {
                column(class = "kirin-ext-ui__field") {
                    {label_view}
                    Select(value = value_binding) {
                        SelectTrigger(size = SelectTriggerSize::Sm, label = aria_label) {
                            SelectValue()
                        }
                        SelectContent {
                            {options
                                .get_value()
                                .into_iter()
                                .map(|opt| {
                                    view! {
                                        SelectItem(value = opt.value, text = opt.label.clone()) {{opt.label}}
                                    }
                                    .into_view()
                                })
                                .collect::<Vec<_>>()}
                        }
                    }
                }
            })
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
            let title = empty.title.clone();
            let desc = empty.description.clone().map(|d| {
                view! { text(class = "kirin-ext-ui__text--muted") {{d}} }.into_view()
            });
            AnyView::new(view! {
                column(class = "kirin-ext-ui__empty") {
                    text(class = "kirin-ext-ui__heading") {{title}}
                    {desc}
                }
            })
        }
        NodeKind::Progress(prog) => {
            let text = if prog.total > 0 {
                let pct = prog.done.min(prog.total).saturating_mul(100) / prog.total;
                if prog.message.is_empty() {
                    format!("{pct}% ({}/{})", prog.done, prog.total)
                } else {
                    format!("{} ({pct}%)", prog.message)
                }
            } else if prog.message.is_empty() {
                tr!("extension-panel-loading")
            } else {
                prog.message.clone()
            };
            AnyView::new(view! {
                column(class = "kirin-ext-ui__progress") {
                    text(class = "kirin-ext-ui__text--muted") {{text}}
                }
            })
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
    let columns = table.columns.clone();
    let row_count = table.row_count;
    let default_sort = table.sort;
    let table_windows = cb.table_windows;
    let on_rows = Rc::clone(&cb.on_rows);
    let cb_rows = cb.clone();

    // Ensure the initial visible window is requested when not cached yet.
    let needs_fetch = table_windows.with_untracked(|m| !m.contains_key(&key));
    if needs_fetch && row_count > 0 {
        (cb.on_rows)(
            key.clone(),
            0,
            row_count.min(TABLE_PAGE_SIZE),
            default_sort,
        );
    }

    let key_for_view = key.clone();
    AnyView::new(view! {
        column(class = "kirin-ext-ui__table") {
            {move || {
                let window = table_windows
                    .with(|m| m.get(&key_for_view).cloned())
                    .unwrap_or_else(|| TableWindow {
                        start: 0,
                        sort: default_sort,
                        rows: Vec::new(),
                    });
                let current_sort = window.sort.or(default_sort);
                let header_cells: Vec<AnyView> = columns
                    .iter()
                    .enumerate()
                    .map(|(col_idx, col)| {
                        let col_u32 = col_idx as u32;
                        let indicator = match current_sort {
                            Some(s) if s.column == col_u32 && s.descending => " ↓",
                            Some(s) if s.column == col_u32 => " ↑",
                            _ => "",
                        };
                        let label = format!("{}{indicator}", col.label);
                        if col.sortable {
                            let on_rows = Rc::clone(&on_rows);
                            let k = key_for_view.clone();
                            let next_sort = toggle_sort(current_sort, col_u32);
                            let count = row_count.min(TABLE_PAGE_SIZE);
                            AnyView::new(view! {
                                text(
                                    class = "kirin-ext-ui__table-col kirin-ext-ui__table-col--sortable",
                                    on:click = move |_: &mut EventCx<'_, events::Click>| {
                                        on_rows(k.clone(), 0, count, Some(next_sort));
                                    }
                                ) {{label}}
                            })
                        } else {
                            AnyView::new(view! {
                                text(class = "kirin-ext-ui__table-col") {{label}}
                            })
                        }
                    })
                    .collect();

                let row_views: Vec<AnyView> = window
                    .rows
                    .iter()
                    .map(|row| {
                        let cells: Vec<AnyView> = row
                            .cells
                            .iter()
                            .map(|cell| match cell {
                                TableCell::Text(t) => {
                                    let t = t.clone();
                                    AnyView::new(view! {
                                        text(class = "kirin-ext-ui__table-cell") {{t}}
                                    })
                                }
                                TableCell::AddressLink(link) => {
                                    let link_view = render_address_link(link, &cb_rows);
                                    AnyView::new(view! {
                                        row(class = "kirin-ext-ui__table-cell") {
                                            {link_view}
                                        }
                                    })
                                }
                            })
                            .collect();
                        AnyView::new(view! {
                            row(class = "kirin-ext-ui__table-row") {
                                {cells}
                            }
                        })
                    })
                    .collect();

                let start = window.start;
                let end = start.saturating_add(window.rows.len() as u32).min(row_count);
                let has_prev = start > 0;
                let has_next = end < row_count;
                let prev_start = start.saturating_sub(TABLE_PAGE_SIZE);
                let next_start = start.saturating_add(TABLE_PAGE_SIZE);
                let on_rows_prev = Rc::clone(&on_rows);
                let on_rows_next = Rc::clone(&on_rows);
                let k_prev = key_for_view.clone();
                let k_next = key_for_view.clone();
                let range_label = if row_count == 0 {
                    tr!("extension-panel-rows-empty")
                } else {
                    tr!(
                        "extension-panel-rows-range",
                        start = start.saturating_add(1),
                        end = end.max(start.saturating_add(1)).min(row_count),
                        total = row_count
                    )
                };

                AnyView::new(view! {
                    column {
                        row(class = "kirin-ext-ui__table-header") {
                            {header_cells}
                        }
                        {row_views}
                        row(class = "kirin-ext-ui__table-footer") {
                            text {{range_label}}
                            row(class = "kirin-ext-ui__row") {
                                Button(
                                    variant = ButtonVariant::Outline,
                                    size = ButtonSize::Sm,
                                    disabled = !has_prev,
                                    on:click = move |_: &mut EventCx<'_, events::Click>| {
                                        let count = clamp_window(prev_start, row_count, TABLE_PAGE_SIZE);
                                        on_rows_prev(k_prev.clone(), prev_start, count, current_sort);
                                    }
                                ) {{tr!("extension-panel-prev-page")}}
                                Button(
                                    variant = ButtonVariant::Outline,
                                    size = ButtonSize::Sm,
                                    disabled = !has_next,
                                    on:click = move |_: &mut EventCx<'_, events::Click>| {
                                        let count = clamp_window(next_start, row_count, TABLE_PAGE_SIZE);
                                        on_rows_next(k_next.clone(), next_start, count, current_sort);
                                    }
                                ) {{tr!("extension-panel-next-page")}}
                            }
                        }
                    }
                })
            }}
        }
    })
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

/// Computes the next [`TableSort`] when clicking sortable column `column`.
pub(crate) fn toggle_sort(current: Option<TableSort>, column: u32) -> TableSort {
    match current {
        Some(s) if s.column == column => TableSort {
            column,
            descending: !s.descending,
        },
        _ => TableSort {
            column,
            descending: false,
        },
    }
}

/// Clamps a requested table window size to the remaining rows from `start`.
pub(crate) fn clamp_window(start: u32, total: u32, page_size: u32) -> u32 {
    total.saturating_sub(start).min(page_size)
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
    fn toggle_sort_cycles_direction_and_resets_on_new_column() {
        let first = toggle_sort(None, 2);
        assert_eq!(
            first,
            TableSort {
                column: 2,
                descending: false
            }
        );
        let second = toggle_sort(Some(first), 2);
        assert_eq!(
            second,
            TableSort {
                column: 2,
                descending: true
            }
        );
        let switched = toggle_sort(Some(second), 0);
        assert_eq!(
            switched,
            TableSort {
                column: 0,
                descending: false
            }
        );
    }

    #[test]
    fn clamp_window_never_exceeds_remaining_rows() {
        assert_eq!(clamp_window(0, 120, 50), 50);
        assert_eq!(clamp_window(100, 120, 50), 20);
        assert_eq!(clamp_window(150, 120, 50), 0);
    }
}
