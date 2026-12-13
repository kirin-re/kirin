//! List of every type of the program beside the selected type.
//!
//! The types are sorted by name. The header of the list counts them and has a New menu, Import C…,
//! Undo, and the toggle that links or unlinks the panel.

use std::rc::Rc;

use crate::widgets::{IconProps, icons};
use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;
use zgui_ui::prelude::*;

use super::model::Model;
use super::numbers::kind_label;
use crate::panels::bound::{Bound, BoundToggleProps, UndoButtonProps};
use crate::panels::types::NewKind;
use crate::widgets::master_list::{MasterListProps, RowView};
use crate::widgets::sidebar_row::SidebarRowProps;

const ROW: f32 = 24.0;

#[component]
pub(crate) fn Sidebar(model: Model, bound: Bound) -> impl IntoView {
    let ready = Signal::derive_local(move || model.ready());
    let count = Signal::derive_local(move || model.sorted.with(|s| s.len()));
    let selected = Signal::derive_local(move || {
        let selected = model.selected.get()?;
        model
            .sorted
            .with(|s| s.iter().position(|(id, _)| *id == selected))
    });
    let select = UnsyncCallback::new(move |index: usize| {
        let id = model
            .sorted
            .with_untracked(|s| s.get(index).map(|(id, _)| *id));
        if id.is_some() {
            model.select(id);
        }
    });
    let row: RowView = Rc::new(move |index| AnyView::new(view! { TypeRow(model, index) }));
    let menu: RowView = Rc::new(move |index| AnyView::new(view! { TypeMenu(model, index) }));
    view! {
        MasterList(
            summary = Signal::derive_local(move || tr!("types-count", count = count.get())),
            count = count,
            row_size = ROW,
            row_class = "kirin-types-list-row",
            label = tr!("panel-types"),
            selected = selected,
            on_select = select,
            row = row,
            menu = menu
        ) {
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
            Tooltip {
                TooltipTrigger {
                    Button(
                        variant = ButtonVariant::Ghost,
                        size = ButtonSize::IconXs,
                        disabled = Signal::derive_local(move || !ready.get()),
                        a11y:label = tr!("types-import-c-ellipsis"),
                        on:click = move |_| model.open_import()
                    ) {
                        Icon(icon = icons::FILE_TEXT)
                    }
                }
                TooltipContent {{tr!("types-import-c-ellipsis")}}
            }
            UndoButton(context = model.context, enabled = ready)
            BoundToggle(bound = bound)
        }
    }
}

/// Shows the kind, name, and size of the type at `index` of the sorted list.
#[component]
fn TypeRow(model: Model, index: usize) -> impl IntoView {
    let entry = move || model.sorted.with(|s| s.get(index).cloned());
    let kind = move || entry().map(|(_, def)| kind_label(&def)).unwrap_or_default();
    let name = move || entry().map(|(_, def)| def.name).unwrap_or_default();
    let size = move || {
        let (id, _) = entry()?;
        model
            .table
            .with(|t| t.def_size(id, model.layout))
            .ok()
            .map(|size| format!("0x{size:x}"))
    };
    view! {
        SidebarRow(
            kind = Signal::derive_local(move || kind().to_string()),
            name = Signal::derive_local(name),
            mono_name = true,
            trailing = Signal::derive_local(move || size().unwrap_or_default())
        )
    }
}

/// Builds the context menu of the type at `index` of the sorted list.
#[component]
fn TypeMenu(model: Model, index: usize) -> impl IntoView {
    let Some((id, def)) = model.sorted.with_untracked(|s| s.get(index).cloned()) else {
        return AnyView::new(());
    };
    let kind = kind_label(&def);
    let disabled = Signal::derive_local(move || !model.ready());
    let window = try_use_window().map(|w| w.id());
    AnyView::new(view! {
        MenuItem(disabled = disabled, on_select = UnsyncCallback::new(move |()| model.focus_name())) {
            {tr!("types-rename-ellipsis", kind = kind)}
        }
        MenuItem(disabled = disabled, on_select = UnsyncCallback::new(move |()| model.duplicate(id))) {
            {tr!("types-duplicate", kind = kind)}
        }
        MenuItem(on_select = UnsyncCallback::new(move |()| crate::panels::types::copy_as_c(&model.program(), id))) {
            {tr!("types-copy-as-c", kind = kind)}
        }
        MenuSeparator()
        MenuItem(
            destructive = true,
            disabled = disabled,
            on_select = UnsyncCallback::new(move |()| {
                crate::panels::types::delete(model.context.get_value(), id, window);
            })
        ) {{tr!("types-delete", kind = kind)}}
    })
}
