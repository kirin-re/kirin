//! Popover with a search field above a list of rows.
//!
//! Each row has a name and an optional detail line.
//!
//! Typing filters the rows by their label and detail. The arrow keys move through the rows, and
//! Enter picks one. Escape closes the popover. The current row is checked. The file picker of the
//! status bar uses this widget.

use std::rc::Rc;

use crate::widgets::{IconProps, icons};
use zgui::prelude::*;
use zgui_ui::prelude::*;

/// Row of the list.
#[derive(Clone)]
pub struct Entry {
    /// Stable key for the row. zgui keeps the widget of a row whose key does not change while the
    /// entries change.
    pub key: u64,
    pub label: String,
    pub detail: Option<String>,
    pub checked: bool,
    /// Callback that runs when the user picks the row, after the popover closes.
    pub pick: Rc<dyn Fn()>,
}

impl Entry {
    /// Creates a row that shows `label` and runs `pick` when the user picks it.
    pub fn new(key: u64, label: impl Into<String>, pick: impl Fn() + 'static) -> Self {
        Self {
            key,
            label: label.into(),
            detail: None,
            checked: false,
            pick: Rc::new(pick),
        }
    }
    pub fn detail(mut self, detail: Option<String>) -> Self {
        self.detail = detail;
        self
    }
    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }
}

/// Texts of the popover.
#[derive(Clone, Debug)]
pub struct Options {
    /// Placeholder text of the search field.
    pub placeholder: String,
    /// Text shown when no row matches.
    pub empty: String,
}

/// Shows a trigger button that contains `children` and opens a search over `entries`.
///
/// `label` is the accessible name of the trigger. The search field gets focus when the popover
/// opens. Each opening starts a new search.
#[component]
pub fn SearchPopover(
    options: Options,
    #[prop(into)] entries: Signal<Vec<Entry>, LocalStorage>,
    #[prop(into)] label: String,
    #[prop(into, optional)] class: Classes,
    children: Children,
) -> impl IntoView {
    install_stylesheet("kirin-search-popover", include_str!("search_popover.css"));
    let open = RwSignal::new_local(false);
    let Options { placeholder, empty } = options;
    let (placeholder, empty) = (
        StoredValue::new_local(placeholder),
        StoredValue::new_local(empty),
    );
    view! {
        Popover(open = open) {
            PopoverTrigger(variant = ButtonVariant::Ghost, size = ButtonSize::Xs, class = class, a11y:label = label) {
                {children.into_view_once()}
            }
            PopoverContent(class = "kirin-search-popover") {
                // Each opening starts a new search with the input ready for typing.
                Command {
                    CommandInput(placeholder = placeholder.get_value())
                    CommandList(class = "kirin-search-popover-list") {
                        CommandEmpty { {empty.get_value()} }
                        for entry in move || entries.get(), key = |entry: &Entry| entry.key {
                            SearchRow(entry = entry, open = open)
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn SearchRow(entry: Entry, open: RwSignal<bool, LocalStorage>) -> impl IntoView {
    let pick = entry.pick.clone();
    // Rows are searched by their label and their detail.
    let text = match &entry.detail {
        Some(detail) => format!("{} {detail}", entry.label),
        None => entry.label.clone(),
    };
    view! {
        CommandItem(
            value = entry.key.to_string(),
            text = text,
            on_select = zgui::reactive::UnsyncCallback::new(move |()| {
                open.set(false);
                pick();
            })
        ) {
            row(class = "kirin-search-popover-row", attr:data-checked = if entry.checked { "true" } else { "false" }) {
                column(class = "kirin-search-popover-text") {
                    text(class = "kirin-search-popover-label kirin-ellipsis") {{entry.label.clone()}}
                    {entry.detail.clone().map(|detail| AnyView::new(view! {
                        text(class = "kirin-search-popover-detail kirin-ellipsis") {{detail}}
                    }))}
                }
                {entry.checked.then(|| AnyView::new(view! { Icon(icon = icons::CHECK, class = "kirin-search-popover-check") }))}
            }
        }
    }
}
