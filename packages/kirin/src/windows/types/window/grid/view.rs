//! Layout table view.
//!
//! The layout table shows its column headings and its rows in a virtualized list.

use std::sync::Arc;

use crate::state::reactive::Shared;
use kirin_core::types::TypeKind;
use zgui::prelude::*;
#[allow(unused_imports)]
use zgui_ui::prelude::*;

use super::super::model::Model;
use super::cell::ROW;
use super::menu::RowMenuProps;
use super::row::GridRowProps;
use super::{Column, Row, columns, rows, title};

/// Layout of the selected type that the grid draws. The grid computes it again when the type or its
/// table changes.
#[derive(Clone, PartialEq)]
pub(crate) struct Shape {
    pub columns: &'static [Column],
    pub enumeration: bool,
    pub movable: bool,
    pub rows: Shared<Vec<Row>>,
    /// Indices of the fields that have a problem.
    pub problems: Arc<Vec<usize>>,
    pub titles: Vec<&'static str>,
}

/// Draws the layout table of the selected type.
#[component]
pub(crate) fn Grid(model: Model) -> impl IntoView {
    install_stylesheet("kirin-types-grid", include_str!("grid.css"));
    let shape = Memo::new(move |_| {
        let (id, def) = model.current()?;
        let table = model.table.get();
        let columns = columns(&def);
        let problems = table
            .problems(id, &def, model.layout)
            .iter()
            .filter_map(|p| p.field)
            .collect();
        Some(Shape {
            columns,
            enumeration: matches!(def.kind, TypeKind::Enum { .. }),
            movable: matches!(def.kind, TypeKind::Struct { .. }),
            rows: Shared::new(Arc::new(rows(&table, &def, model.layout))),
            problems: Arc::new(problems),
            titles: columns.iter().map(|c| title(&def, *c)).collect(),
        })
    });
    let count =
        Signal::derive_local(move || shape.with(|s| s.as_ref().map_or(0, |s| s.rows.len())));
    let enumeration = move || shape.with(|s| s.as_ref().is_some_and(|s| s.enumeration));
    let heading = move || {
        shape.with(|s| {
            s.as_ref()
                .map(|s| {
                    s.columns
                        .iter()
                        .copied()
                        .zip(s.titles.clone())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        })
    };
    let focus = focused_node();
    let focused = Signal::derive_local(move || {
        focus
            .get()
            .is_some_and(|node| model.grid.focus.contains(node))
    });

    view! {
        column(
            class = "kirin-types-grid",
            class:enumeration = enumeration,
            node_ref = model.grid.focus,
            tabindex = Focus::Programmatic,
            a11y:role = Role::Grid,
            a11y:label = "Layout",
            on:key_down = move |ev| {
                if model.grid_key(ev) {
                    ev.prevent_default();
                    ev.stop_propagation();
                }
            }
        ) {
            row(class = "kirin-types-grid-head") {
                for heading in move || heading(), key = |heading: &(Column, &'static str)| *heading {
                    text(class = "kirin-types-cell", attr:data-column = column_key(heading.0)) {{heading.1}}
                }
            }
            ContextMenu {
                ContextMenuTrigger(class = "kirin-types-grid-body") {
                    VirtualList(
                        count = count,
                        row_size = ROW,
                        label = "Fields",
                        node_ref = model.grid.viewport,
                        class = "kirin-types-grid-rows",
                        row = move |index: usize| view! {
                            GridRow(model = model, shape = shape, index = index, focused = focused)
                        }
                    )
                }
                ContextMenuContent {
                    RowMenu(model = model, shape = shape)
                }
            }
        }
    }
}

/// Returns the `data-column` value of a column. The stylesheet uses it to size the cells.
pub(crate) fn column_key(column: Column) -> &'static str {
    match column {
        Column::Offset => "offset",
        Column::Size => "size",
        Column::Type => "type",
        Column::Name => "name",
        Column::Comment => "comment",
    }
}
