//! Layout table context menu.
//!
//! The layout table has a context menu whose actions apply to the selected rows.

use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;
use zgui_ui::prelude::*;

use super::super::model::Model;
use super::marks::item;
use super::view::Shape;

/// Builds the menu from the rows that are selected when it opens, so that its labels can count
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
    let noun = if shape.enumeration { "member" } else { "field" };
    let plural = if many {
        format!("{count} {noun}s")
    } else {
        noun.to_owned()
    };
    let act = move |action: fn(Model)| UnsyncCallback::new(move |()| action(model));
    let copy = StoredValue::new_local(format!("Copy {plural} as C"));
    let delete = StoredValue::new_local(format!("Delete {plural}"));
    let first = if on_item {
        "Edit cell".to_owned()
    } else {
        format!("Add {noun}")
    };
    AnyView::new(view! {
        MenuItem(disabled = many, on_select = act(|m| m.start_edit(None))) {{first}}
        if move || on_item && shape.movable {
            MenuItem(disabled = many, on_select = act(|m| m.move_item(-1))) {"Move up"}
            MenuItem(disabled = many, on_select = act(|m| m.move_item(1))) {"Move down"}
        } else {}
        if move || on_item {
            MenuSeparator()
            MenuItem(on_select = act(Model::copy_rows)) {{copy.get_value()}}
            MenuItem(destructive = true, on_select = act(Model::remove_item)) {
                {delete.get_value()}
            }
        } else {}
        if move || !shape.enumeration {
            MenuSeparator()
            MenuItem(on_select = act(Model::pack)) {"Pack fields"}
        } else {}
    })
}
