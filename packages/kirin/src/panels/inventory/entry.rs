//! Inventory rows for symbols, annotations, types, and regions.
//!
//! Clicking the row goes to its address, and clicking a type opens the Types panel.

use kirin_app::inventory::{Category, Symbol};
use kirin_app::knowledge::Property;
use kirin_core::Selection;
use zgui::prelude::*;

use super::view::{Context, MenuTarget};
use crate::widgets::icons;
use crate::widgets::sidebar_row::SidebarRowProps;

/// Returns the icon and color class for a symbol row.
///
/// Imports and exports use the function and data icons so that they match the code and data they
/// link to.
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

/// Creates the entry for row `row`.
///
/// Clicking navigates to the entry. Double-clicking opens the rename popover for a code or data
/// symbol, or opens a region in the Memory regions panel.
#[component]
pub fn Entry(context: Context, row: usize) -> impl IntoView {
    let data = context
        .inventory
        .rows
        .with_untracked(|rows| rows.get(row).cloned())?;
    let address = data.address?;
    let category = data.category;
    let function = data.function;
    let bound = context.bound;
    let range = (address, data.length);
    let selected = move || data_contains(&range, bound.address.get());
    let closed = bound.source_closed;
    // Types show their kind and size, matching the Types panel. Other entries show their aside
    // (such as an import's library) in place of the address when present.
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
        let (name, address) = (data.label.as_str(), format!("{address:#x}"));
        if selected() {
            tr!("inventory-go-to-selected", name = name, address = address)
        } else {
            tr!("inventory-go-to", name = name, address = address)
        }
    };
    let detail = data.detail.clone();
    // A type row already shows its whole detail (kind and size), so it has no tooltip.
    let tooltip = move || {
        if closed.get_untracked() {
            Some(tr!("panels-followed-view-closed"))
        } else {
            (category != Category::Types).then(|| detail.clone())
        }
    };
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
    let node = NodeRef::new();
    let double_click = move |_: &mut EventCx<'_, events::DoubleClick>| {
        if closed.get_untracked() {
            return;
        }
        match category {
            Category::Regions => super::open::memory(context, Some(address)),
            Category::Code | Category::Data => {
                let Some(mut program) = context.bound.context() else {
                    return;
                };
                if !program.program.regions.iter().any(|r| r.contains(address)) {
                    return;
                }
                program.selection = Selection::Object(program.program.location(address));
                if let (Some(window), Some(at)) =
                    (context.here(), crate::widgets::popover::Rect::of(node))
                {
                    crate::widgets::popover::anchor_at_pointer(window.id(), at.x, at.y);
                }
                crate::forms::annotation::edit(program, Property::Name);
            }
            _ => {}
        }
    };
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

/// Returns `true` if `address` is inside the entry. `Row::contains` uses the same test.
fn data_contains(&(start, length): &(u64, u64), address: u64) -> bool {
    address >= start && address - start < length
}
