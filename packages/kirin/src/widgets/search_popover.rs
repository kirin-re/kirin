//! A popover with a search field above a list of rows. Each row has a name and an optional detail
//! line.
//!
//! Typing filters the rows by their label and detail. The arrow keys move through the rows, and
//! Enter picks one. Escape closes the popover. The current row is checked. The status bar's file
//! picker uses this widget.

use std::rc::Rc;

use crate::widgets::{IconProps, icons};
use zgui::prelude::*;
use zgui_ui::prelude::*;

/// One row of the list.
#[derive(Clone)]
pub struct Entry {
    /// Stable key for the row. Rows that keep their key keep their widget while the entries change.
    pub key: u64,
    pub label: String,
    pub detail: Option<String>,
    pub checked: bool,
    /// Runs when the user picks the row, after the popover closes.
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

/// The popover's texts.
#[derive(Clone, Copy, Debug)]
pub struct Options {
    /// The placeholder text of the search field.
    pub placeholder: &'static str,
    /// The text shown when no row matches.
    pub empty: &'static str,
}

/// Shows a trigger button holding `children` that opens a search over `entries`.
///
/// `label` is the accessible name of the trigger. The search field receives focus when the
/// popover opens. Each opening starts a fresh search.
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
    view! {
        Popover(open = open) {
            PopoverTrigger(variant = ButtonVariant::Ghost, size = ButtonSize::Xs, class = class, a11y:label = label) {
                {children.into_view_once()}
            }
            PopoverContent(class = "kirin-search-popover") {
                // Each opening starts a fresh search, and the input takes typing at once.
                Command {
                    CommandInput(placeholder = placeholder.to_owned())
                    CommandList(class = "kirin-search-popover-list") {
                        CommandEmpty { {empty} }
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
    // Searched by its label and its detail.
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
