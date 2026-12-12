//! Lists of the Inventory groups, in which only the rows in view exist.
//!
//! In Symbols, the list also contains the subgroup headers. The current header is pinned to the top
//! until the next one pushes it up.

use std::rc::Rc;

use crate::widgets::location_menu::LocationMenuItemsProps;
use crate::widgets::{IconProps, icons};
use kirin_app::inventory::Category;
use kirin_core::types::TypeId;
use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;
use zgui_ui::prelude::*;
use zgui_ui::virtualize::{VirtualWindow, Virtualize};

use super::entry::EntryProps;
use super::grouped::GROUPS;
use super::items::{Item, Items};
use super::model::ROW;
use super::view::{Context, MenuTarget};
use crate::state::reactive::local_memo;

#[component]
pub fn GroupList(context: Context, index: usize) -> impl IntoView {
    let category = GROUPS[index];
    let arranged = context.arranged;
    let items = local_memo(move || arranged.with(|a| Rc::clone(&a.items[index])));
    let count = Signal::derive_local(move || items.with(|i| i.len()));
    let height = move || arranged.with(|a| a.placed[index].list);
    // The gutter is decided from the layout instead of being measured so that it cannot flip while
    // the group animates.
    let gutter = move || arranged.with(|a| a.placed[index].list + 0.5 < a.demand[index]);
    let port = context.inventory.ports[index];
    let seen = Virtualize::new(port, count, ROW, 4);
    let window = Signal::derive_local(move || seen.window());
    let symbols = category == Category::Symbols;
    let flag = |on: bool| on.then(String::new);
    view! {
        column(
            class = "kirin-inventory__list",
            attr:data-symbols = flag(symbols),
            style:height = move || Some(format!("{}px", height()))
        ) {
            ContextMenu {
                ContextMenuTrigger(class = "kirin-inventory__menu-area") {
                    scroll(
                        node_ref = port,
                        class = "kirin-inventory__port",
                        a11y:role = Role::List,
                        a11y:label = category.title(),
                        attr:data-gutter = move || flag(gutter())
                    ) {
                        {symbols.then(|| AnyView::new(view! { Sticky(context = context, items = items, window = window) }))}
                        column(
                            class = "kirin-inventory__pane",
                            style:padding-top = move || Some(format!("{}px", window.get().lead.max(0.))),
                            style:padding-bottom = move || Some(format!("{}px", window.get().trail.max(0.))),
                            style:margin-top = move || Some(format!("{}px", window.get().lead.min(0.))),
                            style:margin-bottom = move || Some(format!("{}px", window.get().trail.min(0.)))
                        ) {
                            for position in move || {
                                let shown = window.get();
                                let end = shown.end().min(count.get());
                                (shown.first.min(end)..end).collect::<Vec<_>>()
                            }, key = |position: &usize| *position {
                                Slot(context = context, items = items, position = position)
                            }
                        }
                    }
                }
                ContextMenuContent {
                    {move || context.menu.get().map(|target| AnyView::new(view! { RowMenu(context = context, target = target) }))}
                }
            }
        }
    }
}

/// Creates one position of the list, which is an entry or a subgroup header.
///
/// While a subgroup above the position opens or closes, the position is drawn higher than its slot.
#[component]
fn Slot(
    context: Context,
    items: ReadSignal<Rc<Items>, LocalStorage>,
    position: usize,
) -> impl IntoView {
    let item = local_memo(move || items.with(|i| (position < i.len()).then(|| i.row(position))));
    let shift = local_memo(move || items.with(|i| i.shift(position)));
    let rows = context.inventory.rows;
    view! {
        box(class = "kirin-inventory__slot") {
            box(
                class = "kirin-inventory__shifted",
                style:top = move || Some(format!("{}px", -shift.get()))
            ) {
                {move || {
                    // Tracking the rows redraws the slot when a rebuild replaces them.
                    rows.track();
                    match item.get() {
                        Some(Item::Entry(row)) => Some(AnyView::new(view! { Entry(context = context, row = row) })),
                        Some(header @ Item::Header { .. }) => Some(AnyView::new(view! {
                            SubgroupHeader(context = context, item = header)
                        })),
                        None => None,
                    }
                }}
            }
        }
    }
}

/// Shows the current subgroup header of Symbols, pinned to the top of the list.
///
/// The next header pushes it up as it scrolls into view.
#[component]
fn Sticky(
    context: Context,
    items: ReadSignal<Rc<Items>, LocalStorage>,
    window: Signal<VirtualWindow, LocalStorage>,
) -> impl IntoView {
    let port = context.inventory.ports[0];
    let scroll = port.observe_scroll();
    let placed = local_memo(move || {
        let scale = port.scale();
        let scale = if scale > 0. { scale } else { 1. };
        let top = scroll.get().offset.y.0 / scale;
        if top <= 0. {
            return None;
        }
        // Rows are laid out from the first row of the window, which is at `lead`. A list too long
        // for its container maps its scroll range onto the rows, so positions come from the window.
        let shown = window.get();
        let row_top = |index: usize| shown.lead + (index as f32 - shown.first as f32) * ROW;
        items.with(|items| {
            let past = ((top - shown.lead) / ROW).floor().max(0.) as usize;
            let first = (shown.first + past).min(items.len().saturating_sub(1));
            let (header, end) = items.heading(first)?;
            let shift = items.shift(end);
            // The header is at the top, unless the next header pushes it up.
            let y = (row_top(end) - shift - top - ROW).min(0.);
            Some((items.row(header), (y * 2.).round() / 2.))
        })
    });
    let header = local_memo(move || placed.with(|p| p.as_ref().map(|(item, _)| item.clone())));
    view! {
        box(
            class = "kirin-inventory__sticky",
            attr:data-hidden = move || placed.with(Option::is_none).then(String::new),
            style:transform = move || placed.with(|p| p.as_ref().map(|(_, y)| format!("translateY({y}px)")))
        ) {
            {move || header.get().map(|item| AnyView::new(view! {
                SubgroupHeader(context = context, item = item, sticky = true)
            }))}
        }
    }
}

/// Creates the header row of a subgroup in the list of Symbols. The row collapses or expands it.
#[component]
fn SubgroupHeader(
    context: Context,
    item: Item,
    #[prop(default = false)] sticky: bool,
) -> impl IntoView {
    let Item::Header {
        category,
        count,
        closed,
    } = item
    else {
        return None::<AnyView>;
    };
    let inventory = context.inventory;
    let label = format!("{} ({count})", category.title());
    let accessible = if closed {
        tr!("inventory-expand-group", group = label.as_str())
    } else {
        tr!("inventory-collapse-group", group = label.as_str())
    };
    // The primary press opens or closes the group. Keyboard activation arrives as a click, which
    // the click handler accepts.
    let toggle = move || {
        inventory.toggle(category);
        // A toggle from the pinned copy can move its header out of view. The list then scrolls back
        // to that header at the top, where the user saw it.
        if sticky {
            inventory.reveal_subgroup(category);
        }
    };
    Some(AnyView::new(view! {
        row(class = "kirin-inventory__subheader") {
            control(
                class = "kirin-inventory__toggle",
                tabindex = Focus::Sequential,
                a11y:role = Role::Button,
                a11y:label = accessible,
                a11y:expanded = !closed,
                on:pointer_down = move |ev| {
                    if crate::widgets::press::primary_press(ev) {
                        toggle();
                    } else if ev.button == Some(PointerButton::Secondary) {
                        context.menu.set(Some(MenuTarget::Subgroup { category }));
                    }
                },
                on:click = move |ev| {
                    if crate::widgets::press::keyboard_click(ev) {
                        toggle();
                    }
                }
            ) {
                Icon(
                    icon = if closed { icons::CHEVRON_RIGHT } else { icons::CHEVRON_DOWN },
                    class = "kirin-inventory__chevron"
                )
                text {{label}}
            }
        }
    }))
}

/// Creates the context menu of a list row.
///
/// Rows in Types get the type menu, entries get the location menu, and subgroup headers get their
/// own menu.
#[component]
fn RowMenu(context: Context, target: MenuTarget) -> impl IntoView {
    let inventory = context.inventory;
    match target {
        MenuTarget::Subgroup { category } => {
            let closed = inventory
                .active_collapsed_untracked()
                .with_untracked(|c| c.contains(&category));
            Some(AnyView::new(view! {
                MenuItem(on_select = UnsyncCallback::new(move |()| inventory.toggle(category))) {
                    {if closed { tr!("expand-section") } else { tr!("collapse-section") }}
                }
            }))
        }
        MenuTarget::Entry {
            category: Category::Types,
            address,
            ..
        } => Some(AnyView::new(
            view! { TypeMenu(context = context, id = address) },
        )),
        MenuTarget::Entry {
            category,
            address,
            function,
        } => {
            let program = context.companion.bound.context()?;
            let renamable = !context.companion.bound.source_closed.get_untracked()
                && matches!(category, Category::Code | Category::Data);
            let rename = renamable.then(|| {
                UnsyncCallback::new(move |()| super::rename::start(context, category, address))
            });
            let edit_region = (category == Category::Regions).then(|| {
                UnsyncCallback::new(move |()| super::open::memory(context, Some(address)))
            });
            Some(AnyView::new(view! {
                LocationMenuItems(
                    context = program,
                    address = address,
                    whole_function = function,
                    rename = rename,
                    edit_region = edit_region
                )
            }))
        }
    }
}

/// Creates the menu of the Types row for the type with ID `id`.
#[component]
fn TypeMenu(context: Context, id: u64) -> impl IntoView {
    // The C keyword of the kind selects the wording of the items.
    let kind = context
        .companion
        .bound
        .context()
        .and_then(|retained| {
            let types = &retained.program.types;
            types.get(TypeId(id as u32)).map(|def| def.kind.keyword())
        })
        .unwrap_or("type");
    let (edit, copy, delete) = (
        tr!("inventory-edit-type", kind = kind),
        tr!("inventory-copy-type", kind = kind),
        tr!("inventory-delete-type", kind = kind),
    );
    view! {
        MenuItem(on_select = UnsyncCallback::new(move |()| super::open::types(context, Some(id)))) {
            {edit}
        }
        MenuItem(on_select = UnsyncCallback::new(move |()| super::open::copy_type(context, id))) {
            {copy}
        }
        MenuSeparator()
        MenuItem(destructive = true, on_select = UnsyncCallback::new(move |()| super::open::delete_type(context, id))) {
            {delete}
        }
    }
}
