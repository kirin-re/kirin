//! Top-level groups of the Inventory with their headers and lists.
//!
//! The layout assigns both heights.

use crate::widgets::{IconProps, icons};
use kirin_app::inventory::Category;
use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;
use zgui_ui::prelude::*;

use super::grouped::{GROUPS, SYMBOLS};
use super::list::GroupListProps;
use super::view::Context;
use crate::windows::types::NewKind;

#[component]
pub fn Group(context: Context, index: usize) -> impl IntoView {
    let arranged = context.arranged;
    let height = move || arranged.with(|a| a.placed[index].height);
    view! {
        column(
            class = "kirin-inventory__group",
            style:height = move || Some(format!("{}px", height()))
        ) {
            Header(context = context, index = index)
            if move || arranged.with(|a| a.items[index].len() > 0 && a.placed[index].list > 0.) {
                GroupList(context = context, index = index)
            } else {}
        }
    }
}

/// Creates the header of a group. The header toggles the group and shows its title and count.
///
/// The Regions and Types headers also have an Edit button. Every header has a context menu.
#[component]
fn Header(context: Context, index: usize) -> impl IntoView {
    let category = GROUPS[index];
    let inventory = context.inventory;
    let closed = move || inventory.active_collapsed().with(|c| c.contains(&category));
    let label = move || {
        let count = context.arranged.with(|a| a.totals[index]);
        format!("{} ({count})", category.title())
    };
    let toggle_label = move || {
        if closed() {
            tr!("inventory-expand-group", group = label())
        } else {
            tr!("inventory-collapse-group", group = label())
        }
    };
    let source_closed = context.companion.bound.source_closed;
    let action = match category {
        Category::Regions => Some((icons::MAP, tr!("inventory-edit-memory-regions"))),
        Category::Types => Some((icons::BRACES, tr!("inventory-edit-types"))),
        _ => None,
    };
    let edit = move || match category {
        Category::Regions => super::open::memory(context, None),
        _ => super::open::types(context, None),
    };
    view! {
        ContextMenu {
            ContextMenuTrigger(class = "kirin-inventory__header") {
                control(
                    class = "kirin-inventory__toggle",
                    tabindex = Focus::Sequential,
                    a11y:role = Role::Button,
                    a11y:label = toggle_label,
                    a11y:expanded = move || !closed(),
                    // A press toggles the group. A click toggles it only when it comes from the
                    // keyboard.
                    on:pointer_down = move |ev| {
                        if crate::widgets::press::primary_press(ev) {
                            inventory.toggle(category);
                        }
                    },
                    on:click = move |ev| {
                        if crate::widgets::press::keyboard_click(ev) {
                            inventory.toggle(category);
                        }
                    }
                ) {
                    Icon(
                        icon = Signal::derive_local(move || if closed() { icons::CHEVRON_RIGHT } else { icons::CHEVRON_DOWN }),
                        class = "kirin-inventory__chevron"
                    )
                    text {{label}}
                }
                {action.map(|(icon, label)| AnyView::new(view! {
                    Button(
                        variant = ButtonVariant::Ghost,
                        size = ButtonSize::Xs,
                        class = "kirin-inventory__action",
                        disabled = source_closed,
                        a11y:label = label,
                        on:click = move |_| edit()
                    ) {
                        Icon(icon = icon)
                        text {{tr!("inventory-edit-button")}}
                    }
                }))}
            }
            ContextMenuContent {
                HeaderMenu(context = context, index = index)
            }
        }
    }
}

/// Creates the context menu of a group header.
///
/// The actions of the group come first, and then the expand and collapse items.
#[component]
fn HeaderMenu(context: Context, index: usize) -> impl IntoView {
    let category = GROUPS[index];
    let inventory = context.inventory;
    let disabled = Signal::derive_local(move || context.companion.bound.source_closed.get());
    let closed = inventory
        .active_collapsed_untracked()
        .with_untracked(|c| c.contains(&category));
    let mut items: Vec<AnyView> = Vec::new();
    if category == Category::Types {
        for kind in NewKind::ALL {
            let label = match kind {
                NewKind::Struct => tr!("inventory-new-structure"),
                NewKind::Union => tr!("inventory-new-union"),
                NewKind::Enum => tr!("inventory-new-enumeration"),
                NewKind::Typedef => tr!("inventory-new-typedef"),
            };
            items.push(AnyView::new(view! {
                MenuItem(
                    disabled = disabled,
                    on_select = UnsyncCallback::new(move |()| super::open::create_type(context, kind))
                ) {{label}}
            }));
        }
        items.push(AnyView::new(view! { MenuSeparator() }));
        items.push(AnyView::new(view! {
            MenuItem(
                disabled = disabled,
                on_select = UnsyncCallback::new(move |()| super::open::types(context, None))
            ) {{tr!("inventory-edit-types-ellipsis")}}
        }));
        items.push(AnyView::new(view! { MenuSeparator() }));
    }
    if category == Category::Regions {
        items.push(AnyView::new(view! {
            MenuItem(
                disabled = disabled,
                on_select = UnsyncCallback::new(move |()| super::open::memory(context, None))
            ) {{tr!("inventory-edit-memory-regions-ellipsis")}}
        }));
        items.push(AnyView::new(view! { MenuSeparator() }));
    }
    items.push(AnyView::new(view! {
        MenuItem(on_select = UnsyncCallback::new(move |()| inventory.toggle(category))) {
            {if closed { tr!("expand-section") } else { tr!("collapse-section") }}
        }
    }));
    items.push(AnyView::new(view! {
        MenuItem(on_select = UnsyncCallback::new(move |()| inventory.toggle_all(true))) {{tr!("inventory-expand-all-sections")}}
    }));
    items.push(AnyView::new(view! {
        MenuItem(on_select = UnsyncCallback::new(move |()| inventory.toggle_all(false))) {{tr!("inventory-collapse-all-sections")}}
    }));
    let _ = SYMBOLS;
    items
}
