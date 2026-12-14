//! Sidebar item list for master-detail panels.
//!
//! The list goes on the start side of the panel, under a header. The header shows a summary, such
//! as the number of items, followed by the actions of the panel. Clicking a row selects it.
//! Right-clicking a row selects it too and opens its context menu.

use std::rc::Rc;

use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;
use zgui_ui::prelude::*;

use crate::widgets::scroll::follow_row;
use crate::widgets::search_bar::SearchBarProps;

/// Row height in CSS pixels for `.kirin-master-list__two-line` rows.
pub const TWO_LINE_ROW: f32 = 44.0;

/// Installs the shared master-list and master-detail stylesheet.
pub fn install() {
    install_stylesheet("kirin-master-list", include_str!("master_list.css"));
}

/// Shows a label and its value in a master-detail property row.
#[component]
pub fn Property(
    #[prop(into)] label: String,
    #[prop(into)] value: String,
    #[prop(default = false)] mono: bool,
) -> impl IntoView {
    install();
    view! {
        row(class = "kirin-property") {
            text(class = "kirin-property__label") {{label}}
            text(class = "kirin-property__value", class:kirin-mono = mono) {{value}}
        }
    }
}

/// Function that builds a view for the row at an index.
pub type RowView = Rc<dyn Fn(usize) -> AnyView>;

/// Shows the list with its header. The children are the actions at the end of the header.
#[allow(clippy::too_many_arguments)]
#[component]
pub fn MasterList(
    /// Text at the start of the header, such as the number of items.
    #[prop(into)]
    summary: Signal<String, LocalStorage>,
    #[prop(into)] count: Signal<usize, LocalStorage>,
    /// Height of a row in CSS pixels.
    row_size: f32,
    /// Class of each row, which sets the layout of its content.
    row_class: &'static str,
    /// Accessible label of the list.
    #[prop(into)]
    label: String,
    /// Selected row. The list keeps it in view.
    #[prop(into)]
    selected: Signal<Option<usize>, LocalStorage>,
    /// Counter that brings the selected row into view again whenever it rises.
    #[prop(optional)]
    reveal: Option<RwSignal<u64, LocalStorage>>,
    /// If true, every row except the selected one is disabled.
    #[prop(into, default = Signal::stored_local(false))]
    locked: Signal<bool, LocalStorage>,
    /// Callback called with the row that the user selects.
    on_select: UnsyncCallback<usize>,
    /// Builds the content of a row.
    row: RowView,
    /// Optional search query signal; when set, shows a [`SearchBar`] under the header.
    #[prop(optional)]
    search: Option<RwSignal<String, LocalStorage>>,
    /// Placeholder text for the optional search bar.
    #[prop(optional, into)]
    search_placeholder: Option<String>,
    /// Builds the context menu items for a row.
    menu: RowView,
    children: Children,
) -> impl IntoView {
    install();
    let port = NodeRef::new();
    let reveal = reveal.unwrap_or_else(|| RwSignal::new_local(0));
    follow_row(port, row_size, reveal, move || selected.get());
    // Row whose context menu is open.
    let open = RwSignal::new_local(None::<usize>);
    let item = move |index: usize| {
        let is_selected = move || selected.get() == Some(index);
        let content = row(index);
        view! {
            control(
                class = format!("kirin-list-row kirin-master-list__row {row_class}"),
                attr:data-selected = move || is_selected().then(String::new),
                tabindex = {Focus::Programmatic},
                a11y:role = {Role::ListItem},
                a11y:selected = is_selected,
                a11y:disabled = move || locked.get() && !is_selected(),
                on:click = move |_| on_select.run(index),
                on:pointer_down = move |ev| {
                    if ev.button == Some(PointerButton::Secondary) {
                        on_select.run(index);
                        open.set(Some(index));
                    }
                }
            ) {
                {content}
            }
        }
    };
    let menu = StoredValue::new_local(menu);
    let menu_view = move || {
        open.get().map_or_else(
            || AnyView::new(()),
            |index| menu.with_value(|menu| menu(index)),
        )
    };
    view! {
        column(class = "kirin-master-list") {
            row(class = "kirin-master-list__head") {
                text(class = "kirin-master-list__summary kirin-ellipsis") {{move || summary.get()}}
                {children.into_view_once()}
            }
            {search.map(|value| {
                let placeholder = search_placeholder.unwrap_or_else(|| "Filter…".to_owned());
                view! {
                    box(class = "kirin-master-list__search") {
                        SearchBar(value = value, placeholder = placeholder)
                    }
                }
                .into_view()
            })}
            ContextMenu {
                ContextMenuTrigger(class = "kirin-master-list__body") {
                    VirtualList(
                        count = count,
                        row_size = row_size,
                        label = label,
                        node_ref = port,
                        class = "kirin-master-list__rows",
                        row = item
                    )
                }
                ContextMenuContent {
                    {menu_view}
                }
            }
        }
    }
}
