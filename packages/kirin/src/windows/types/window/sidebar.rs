//! List of every type of the program beside the selected type.
//!
//! The types are sorted by name. A bar above the list has a New menu. In a wide window, the bar
//! also has an Import C… button.

use crate::widgets::{IconProps, icons};
use kirin_core::types::TypeId;
use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;
use zgui_ui::prelude::*;

use super::model::Model;
use super::numbers::kind_label;
use crate::widgets::sidebar_row::SidebarRowProps;
use crate::windows::types::NewKind;

const ROW: f32 = 24.0;

#[component]
pub(crate) fn Sidebar(model: Model) -> impl IntoView {
    let ready = Signal::derive_local(move || model.ready());
    let count = Signal::derive_local(move || model.sorted.with(|s| s.len()));
    // In a narrow window, the bar has no Import C… button. The New menu still offers it.
    let window = use_window();
    let wide = move || window.size().get().width.0 * 0.28 >= 220.0;
    let menu_type = RwSignal::new_local(None::<TypeId>);
    view! {
        column(class = "kirin-types-sidebar") {
            row(class = "kirin-types-sidebar-bar") {
                DropdownMenu {
                    DropdownMenuTrigger(
                        variant = ButtonVariant::Ghost,
                        size = ButtonSize::Sm,
                        disabled = Signal::derive_local(move || !ready.get())
                    ) {
                        Icon(icon = icons::PLUS) {}
                        {{tr!("new")}}
                    }
                    DropdownMenuContent {
                        for kind in move || NewKind::ALL.to_vec(), key = |kind: &NewKind| *kind {
                            MenuItem(on_select = UnsyncCallback::new(move |()| model.create(kind))) {{kind.label()}}
                        }
                        MenuSeparator()
                        MenuItem(on_select = UnsyncCallback::new(move |()| model.open_import())) {{tr!("types-import-c-ellipsis")}}
                    }
                }
                box(class = "kirin-spacer")
                if move || wide() {
                    Button(
                        variant = ButtonVariant::Ghost,
                        size = ButtonSize::Sm,
                        disabled = Signal::derive_local(move || !ready.get()),
                        on:click = move |_| model.open_import()
                    ) {
                        Icon(icon = icons::FILE_TEXT) {}
                        {{tr!("types-import-c-ellipsis")}}
                    }
                } else {}
            }
            if move || count.get() > 0 {
                ContextMenu {
                    ContextMenuTrigger(class = "kirin-types-list-body") {
                        VirtualList(
                            count = count,
                            row_size = ROW,
                            label = tr!("window-types"),
                            class = "kirin-types-list",
                            row = move |index: usize| view! {
                                TypeRow(model = model, index = index, menu_type = menu_type)
                            }
                        )
                    }
                    ContextMenuContent {
                        TypeMenu(model = model, menu_type = menu_type)
                    }
                }
            }
        }
    }
}

#[component]
fn TypeRow(
    model: Model,
    index: usize,
    menu_type: RwSignal<Option<TypeId>, LocalStorage>,
) -> impl IntoView {
    let entry = move || model.sorted.with(|s| s.get(index).cloned());
    let id = move || entry().map(|(id, _)| id);
    let kind = move || entry().map(|(_, def)| kind_label(&def)).unwrap_or_default();
    let name = move || entry().map(|(_, def)| def.name).unwrap_or_default();
    let size = move || {
        let id = id()?;
        model
            .table
            .with(|t| t.def_size(id, model.layout))
            .ok()
            .map(|size| format!("0x{size:x}"))
    };
    let selected = move || id().is_some() && model.selected.get() == id();
    view! {
        row(
            class = "kirin-list-row kirin-types-list-row",
            attr:data-selected = move || selected().then(String::new),
            a11y:role = Role::ListItem,
            a11y:label = move || format!("{} {}", kind(), name()),
            a11y:selected = selected,
            on:pointer_down = move |ev| {
                let Some(id) = model.sorted.with_untracked(|s| s.get(index).map(|(id, _)| *id)) else {
                    return;
                };
                match ev.button {
                    Some(PointerButton::Primary) => model.select(Some(id)),
                    Some(PointerButton::Secondary) => menu_type.set(Some(id)),
                    _ => {}
                }
            }
        ) {
            SidebarRow(
                kind = Signal::derive_local(move || kind().to_string()),
                name = Signal::derive_local(name),
                mono_name = true,
                trailing = Signal::derive_local(move || size().unwrap_or_default())
            )
        }
    }
}

/// Builds the context menu for the type that was right-clicked.
///
/// The menu is empty when no type was right-clicked.
#[component]
fn TypeMenu(model: Model, menu_type: RwSignal<Option<TypeId>, LocalStorage>) -> impl IntoView {
    let Some(id) = menu_type.get_untracked() else {
        return AnyView::new(());
    };
    let Some(def) = model.table.with_untracked(|t| t.get(id).cloned()) else {
        return AnyView::new(());
    };
    let kind = kind_label(&def);
    let disabled = Signal::derive_local(move || !model.ready());
    AnyView::new(view! {
        MenuItem(
            disabled = disabled,
            on_select = UnsyncCallback::new(move |()| {
                model.select(Some(id));
                model.focus_name();
            })
        ) {{tr!("types-rename-ellipsis", kind = kind)}}
        MenuItem(disabled = disabled, on_select = UnsyncCallback::new(move |()| model.duplicate(id))) {
            {tr!("types-duplicate", kind = kind)}
        }
        MenuItem(on_select = UnsyncCallback::new(move |()| crate::windows::types::copy_as_c(&model.program(), id))) {
            {tr!("types-copy-as-c", kind = kind)}
        }
        MenuSeparator()
        MenuItem(
            destructive = true,
            disabled = disabled,
            on_select = UnsyncCallback::new(move |()| {
                let context = model.context.get_value();
                let window = model.window.get_value().map(|w| w.id());
                crate::windows::types::delete(context, id, window);
            })
        ) {{tr!("types-delete", kind = kind)}}
    })
}
