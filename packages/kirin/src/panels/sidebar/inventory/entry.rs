//! Inventory rows for symbols, annotations, types, and regions.
//!
//! Each Inventory row shows a symbol, an annotation, a type, or a region. Clicking the row goes to
//! its address, and clicking a type opens the Types window.

use crate::widgets::sidebar_row::SidebarRowProps;
use kirin_app::inventory::{Category, Symbol};
use zgui::prelude::*;

use super::rename::RenameFieldProps;
use super::view::{Context, MenuTarget};
use crate::widgets::icons;

/// Returns the icon for a symbol row with its color class.
///
/// Imports and exports use the function and data icons so that they look like the code and data to
/// which they link.
fn symbol_icon(symbol: Symbol) -> (&'static str, &'static str) {
    match symbol {
        Symbol::Function => (icons::SQUARE_FUNCTION, "kirin-symbol-function"),
        // A function named by a signature file uses the function color.
        Symbol::Library => (icons::SQUARE_LIBRARY, "kirin-symbol-library"),
        Symbol::Data => (icons::VARIABLE, "kirin-symbol-data"),
        Symbol::String => (icons::QUOTE, "kirin-symbol-string"),
        Symbol::Label => (icons::TAG, "kirin-symbol-label"),
    }
}

/// Creates the entry for row `row` as its button or as the rename field.
#[component]
pub fn Entry(context: Context, row: usize) -> impl IntoView {
    let found = context
        .inventory
        .rows
        .with_untracked(|rows| rows.get(row).map(|r| (r.category, r.address, r.length)));
    let Some((category, Some(address), length)) = found else {
        return None;
    };
    let bound = context.companion.bound;
    let selected = move || data_contains(&(address, length), bound.address.get());
    let flag = |on: bool| on.then(String::new);
    Some(AnyView::new(view! {
        if move || {
            context
                .inventory
                .renaming
                .with(|r| r.as_ref().is_some_and(|r| r.category == category && r.address == address))
        } {
            row(
                class = "kirin-list-row kirin-inventory__row",
                attr:data-selected = move || flag(selected())
            ) {
                RenameField(context = context, trailing = format!("{address:x}"))
            }
        } else {
            EntryButton(context = context, row = row)
        }
    }))
}

/// Creates the button of an entry. A click goes to the entry, and a double click renames or edits
/// it.
///
/// A double click renames a code or data symbol and opens a region in the Memory regions window.
#[component]
fn EntryButton(context: Context, row: usize) -> impl IntoView {
    let data = context
        .inventory
        .rows
        .with_untracked(|rows| rows.get(row).cloned());
    let data = data?;
    let address = data.address.expect("listed entries have addresses");
    let category = data.category;
    let function = data.function;
    let bound = context.companion.bound;
    let range = data_range(&data);
    let selected = move || data_contains(&range, bound.address.get());
    let closed = bound.source_closed;
    // A type shows its kind and size, as in the Types window. Other entries show their aside (e.g.
    // the library of an import) in place of the address when they have one.
    let (kind, trailing) = match data.detail.split_once(" · ") {
        Some((kind, size)) if category == Category::Types => {
            (Some(kind.to_owned()), size.to_owned())
        }
        _ if data.aside.is_some() => (None, data.aside.clone().unwrap_or_default()),
        _ => (None, format!("{address:x}")),
    };
    let icon = data.symbol.map(symbol_icon);
    let label = data.label.clone();
    let accessible = move || {
        format!(
            "Go to {} at 0x{address:x}{}",
            data.label,
            if selected() {
                ", contains current selection"
            } else {
                ""
            }
        )
    };
    let detail = data.detail.clone();
    // A type row already shows its whole detail (kind and size), so it has no tooltip.
    let tooltip = move || {
        if closed.get_untracked() {
            Some("Source closed; reconnect this panel to navigate.".to_owned())
        } else {
            (category != Category::Types).then(|| detail.clone())
        }
    };
    let renamable =
        move || !closed.get_untracked() && matches!(category, Category::Code | Category::Data);
    let mono = category != Category::Annotations;
    let flag = |on: bool| on.then(String::new);
    let activate = move || {
        if closed.get_untracked() {
            return;
        }
        match category {
            Category::Types => super::open::types(context, Some(address)),
            _ => context.navigate(address, function),
        }
    };
    // A pointer press activates the entry, so the click after it does nothing. Only a keyboard
    // click activates the entry here.
    let click = move |ev: &mut EventCx<'_, events::Click>| {
        if crate::widgets::press::keyboard_click(ev) {
            activate();
        }
    };
    let double_click = move |_: &mut EventCx<'_, events::DoubleClick>| {
        if closed.get_untracked() {
            return;
        }
        if category == Category::Regions {
            super::open::memory(context, Some(address));
        } else if renamable() {
            super::rename::start(context, category, address);
        }
    };
    let node = NodeRef::new();
    let press = move |ev: &mut EventCx<'_, events::PointerDown>| {
        context.tip.leave();
        if crate::widgets::press::primary_press(ev) {
            activate();
        } else if ev.button == Some(PointerButton::Secondary) {
            context.menu.set(Some(MenuTarget::Entry {
                category,
                address,
                function,
            }));
        }
    };
    let content = match (icon, kind) {
        (Some(icon), _) => AnyView::new(view! {
            SidebarRow(icon = icon, name = label, mono_name = mono, trailing = trailing)
        }),
        (None, Some(kind)) => AnyView::new(view! {
            SidebarRow(kind = kind, name = label, mono_name = mono, trailing = trailing)
        }),
        (None, None) => AnyView::new(view! {
            SidebarRow(name = label, mono_name = mono, trailing = trailing)
        }),
    };
    Some(AnyView::new(view! {
        box(class = "kirin-inventory__tip") {
                control(
                    node_ref = node,
                    class = "kirin-list-row kirin-inventory__row",
                    tabindex = Focus::Sequential,
                    a11y:role = Role::Button,
                    a11y:label = accessible,
                    a11y:disabled = move || closed.get(),
                    attr:data-selected = move || flag(selected() && !closed.get()),
                    attr:data-closed = move || flag(closed.get()),
                    on:click = click,
                    on:double_click = double_click,
                    on:pointer_down = press,
                    on:pointer_enter = move |_| {
                        if let Some(text) = tooltip() {
                            context.tip.enter(node, text);
                        }
                    },
                    on:pointer_leave = move |_| context.tip.leave()
                ) {
                    {content}
                }
        }
    }))
}

/// Returns the start address and length of an entry.
fn data_range(row: &kirin_app::inventory::Row) -> (u64, u64) {
    (row.address.unwrap_or_default(), row.length)
}

/// Returns `true` if `address` is inside the entry. `Row::contains` uses the same test.
fn data_contains(&(start, length): &(u64, u64), address: u64) -> bool {
    address >= start && address - start < length
}
