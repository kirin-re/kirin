//! Rows of the layout table with their cells, including the cell being edited.

use zgui::prelude::*;
use zgui::reactive::RenderEffect;
use zgui_ui::prelude::*;

use super::super::model::Model;
use super::view::{Shape, column_key};
use super::{Column, Cursor, Key, Move};
use crate::widgets::type_input::TypeInputProps;

/// Draws the row at `index` in `shape` with a cell for each column.
#[component]
pub(crate) fn GridRow(
    model: Model,
    shape: Memo<Option<Shape>>,
    index: usize,
    focused: Signal<bool, LocalStorage>,
) -> impl IntoView {
    let key = move || {
        shape.with(|s| {
            s.as_ref()
                .and_then(|s| s.rows.get(index))
                .map_or(Key::New, |r| r.key)
        })
    };
    let columns =
        move || shape.with(|s| s.as_ref().map(|s| s.columns.to_vec()).unwrap_or_default());
    let selected = move || {
        let cursor = model.grid.cursor.get();
        let key = key();
        model.grid.marks.with(|m| m.selects(key, cursor))
    };
    view! {
        row(
            class = "kirin-types-row",
            class:selected = selected,
            class:focused = move || focused.get(),
            class:gap = move || matches!(key(), Key::Gap(_)),
            a11y:role = Role::Row,
            a11y:selected = selected
        ) {
            for column in move || columns(), key = |column: &Column| *column {
                GridCell(model = model, shape = shape, index = index, column = column, focused = focused)
            }
        }
    }
}

/// Draws one cell of a row.
///
/// Shows the cell text, a placeholder, or the inline editor while the cell is being edited.
#[component]
fn GridCell(
    model: Model,
    shape: Memo<Option<Shape>>,
    index: usize,
    column: Column,
    focused: Signal<bool, LocalStorage>,
) -> impl IntoView {
    let key = move || {
        shape.with(|s| {
            s.as_ref()
                .and_then(|s| s.rows.get(index))
                .map_or(Key::New, |r| r.key)
        })
    };
    let text = move || {
        shape.with(|s| {
            s.as_ref()
                .and_then(|s| s.rows.get(index))
                .and_then(|r| r.cells.iter().find(|(c, _)| *c == column))
                .map(|(_, text)| text.clone())
                .unwrap_or_default()
        })
    };
    let enumeration = move || shape.with(|s| s.as_ref().is_some_and(|s| s.enumeration));
    let placeholder = move || match (key(), column) {
        (Key::New, Column::Type) if !enumeration() => Some(tr!("types-add-field-placeholder")),
        (Key::New, Column::Name) if enumeration() => Some(tr!("types-add-member-placeholder")),
        // `undefined` is the type name of bytes that no field covers. Like other type names, it
        // is not translated.
        (Key::Gap(_), Column::Type) => Some("undefined".to_owned()),
        _ => None,
    };
    let key_untracked = move || {
        shape.with_untracked(|s| {
            s.as_ref()
                .and_then(|s| s.rows.get(index))
                .map_or(Key::New, |r| r.key)
        })
    };
    let editing_untracked = move || {
        model.grid.editing.get_untracked()
            == Some(Cursor {
                key: key_untracked(),
                column,
            })
    };
    let here = move || Some(Cursor { key: key(), column });
    let at = move || model.grid.cursor.get() == here();
    let editing = move || model.grid.editing.get() == here();
    let problem = move || {
        column == Column::Offset
            && shape.with(|s| {
                s.as_ref()
                    .is_some_and(|s| matches!(key(), Key::Item(i) if s.problems.contains(&i)))
            })
    };
    let mono = move || {
        matches!(column, Column::Offset | Column::Size | Column::Type)
            || (column == Column::Name && !enumeration())
    };
    view! {
        box(
            class = "kirin-types-cell",
            attr:data-column = column_key(column),
            class:cursor = move || at() && (focused.get() || editing()),
            class:muted = move || column == Column::Size,
            class:problem = problem,
            class:mono = mono,
            a11y:role = Role::Cell,
            on:pointer_down = move |ev| {
                if editing_untracked() {
                    return;
                }
                let key = key_untracked();
                match ev.button {
                    Some(PointerButton::Primary) => {
                        let again = model.grid.cursor.get_untracked() == Some(Cursor { key, column });
                        let modifiers = ev.modifiers;
                        model.select_cell(key, Some(column), modifiers.shift(), modifiers.primary());
                        // A second click on the blank row starts a new field or member.
                        if again && key == Key::New {
                            model.start_edit(None);
                        }
                        ev.prevent_default();
                    }
                    Some(PointerButton::Secondary) => {
                        // A right click inside the selection leaves the selection in place for the
                        // menu.
                        let cursor = model.grid.cursor.get_untracked();
                        if !model.grid.marks.with_untracked(|m| m.selects(key, cursor)) {
                            model.select_cell(key, Some(column), false, false);
                        }
                    }
                    _ => {}
                }
            },
            on:double_click = move |_| {
                if !editing_untracked() {
                    model.start_edit(None);
                }
            }
        ) {
            if move || editing() {
                CellEditor(model = model, column = column)
            } else {
                if move || placeholder().is_some() {
                    text(class = "kirin-types-placeholder", class:new = move || key() == Key::New) {
                        {move || placeholder().unwrap_or_default()}
                    }
                } else {
                    text(class = "kirin-types-text kirin-ellipsis") {{text}}
                }
            }
        }
    }
}

/// Creates the field that edits a cell. In the Type column, it offers type names as the user types.
#[component]
fn CellEditor(model: Model, column: Column) -> impl IntoView {
    let field = model.grid.field;
    // The field is focused once it exists, with the caret after its text.
    let focus = RenderEffect::new(move |done: Option<bool>| {
        if done == Some(true) || field.get().is_none() {
            return done.unwrap_or(false);
        }
        field.focus();
        let end = model.grid.cell.with_untracked(String::len);
        field.set_selection(end..end);
        true
    });
    on_cleanup_local(move || drop(focus));
    let on_key = move |ev: &mut EventCx<'_, events::KeyDown>| {
        if model.cell_key(ev) {
            ev.prevent_default();
            ev.stop_propagation();
        }
    };
    // Leaving the cell commits its text, so a click elsewhere keeps what was typed.
    let on_blur = move |_: &mut EventCx<'_, events::FocusOut>| model.commit_edit(Move::Stay);
    if column == Column::Type {
        let types = model.type_source();
        AnyView::new(view! {
            box(class = "kirin-types-editor", on:key_down = on_key, on:focus_out = on_blur) {
                TypeInput(
                    value = model.grid.cell,
                    types = types,
                    layout = model.layout,
                    completion = model.grid.completion,
                    open_on_down = false,
                    node_ref = field,
                    label = tr!("column-type"),
                    class = "kirin-types-cell-input"
                )
            }
        })
    } else {
        AnyView::new(view! {
            box(class = "kirin-types-editor", on:key_down = on_key, on:focus_out = on_blur) {
                Input(
                    value = model.grid.cell,
                    node_ref = field,
                    label = tr!("types-cell"),
                    class = "kirin-types-cell-input"
                )
            }
        })
    }
}
