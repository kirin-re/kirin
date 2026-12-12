//! Context menu of the layout table, whose actions apply to the selected rows.

use kirin_app::keybindings::display;
use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;
use zgui_ui::prelude::*;

use super::super::model::Model;
use super::marks::item;
use super::view::Shape;

/// Builds the menu from the rows that are selected when it opens so that its labels can count
/// them.
#[component]
pub(crate) fn RowMenu(model: Model, shape: Memo<Option<Shape>>) -> impl IntoView {
    let Some(shape) = shape.get_untracked() else {
        return AnyView::new(());
    };
    let cursor = model.grid.cursor.get_untracked();
    let on_item = item(cursor).is_some();
    let count = model.selection().len();
    let many = count > 1;
    let (copy, delete, add) = if shape.enumeration {
        (
            tr!("types-copy-members-as-c", count = count),
            tr!("types-delete-members", count = count),
            tr!("types-add-member"),
        )
    } else {
        (
            tr!("types-copy-fields-as-c", count = count),
            tr!("types-delete-fields", count = count),
            tr!("types-add-field"),
        )
    };
    let act = move |action: fn(Model)| UnsyncCallback::new(move |()| action(model));
    let copy = StoredValue::new_local(copy);
    let delete = StoredValue::new_local(delete);
    let first = if on_item { tr!("types-edit-cell") } else { add };
    AnyView::new(view! {
        // The shortcuts are the keys that `grid_key` handles for the same actions.
        MenuItem(disabled = many, shortcut = display("enter"), on_select = act(|m| m.start_edit(None))) {{first}}
        if move || on_item && shape.movable {
            MenuItem(disabled = many, shortcut = display("alt-up"), on_select = act(|m| m.move_item(-1))) {{tr!("move-up")}}
            MenuItem(disabled = many, shortcut = display("alt-down"), on_select = act(|m| m.move_item(1))) {{tr!("move-down")}}
        } else {}
        if move || on_item {
            MenuSeparator()
            MenuItem(shortcut = display("secondary-c"), on_select = act(Model::copy_rows)) {{copy.get_value()}}
            MenuItem(destructive = true, shortcut = display("delete"), on_select = act(Model::remove_item)) {
                {delete.get_value()}
            }
        } else {}
        if move || !shape.enumeration {
            MenuSeparator()
            MenuItem(on_select = act(Model::pack)) {{tr!("types-pack-fields")}}
        } else {}
    })
}
