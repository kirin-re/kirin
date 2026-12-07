//! A popover with a search field above a list of rows. Each row has a name and an optional detail
//! line.
//!
//! Typing filters on both, the arrow keys and Enter pick a row, and Escape closes the popover. The
//! current row is checked. The status bar's file picker uses it.

use std::rc::Rc;

use crate::widgets::{IconProps, icons};
use zgui::prelude::*;
use zgui_ui::prelude::*;

/// One row of the list.
#[derive(Clone)]
pub struct Entry {
    /// Stable within the list: the row's identity.
    pub key: u64,
    pub label: String,
    pub detail: Option<String>,
    pub checked: bool,
    pub pick: Rc<dyn Fn()>,
}

impl Entry {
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
    pub placeholder: &'static str,
    pub empty: &'static str,
}

/// Shows a trigger button holding `children` that opens a search over `entries`.
///
/// `label` names the trigger for assistive technology. The search field takes focus when the
/// popover opens, and each opening starts a fresh search.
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
                // A fresh search each time it opens, typed into at once.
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
