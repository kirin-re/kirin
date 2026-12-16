//! Bar that draws the fields of a record to scale.
//!
//! Each field is painted as a span. Bytes that no field covers are left blank, and selected fields
//! are outlined. The line below the bar describes the field under the pointer, or the field at the
//! cursor if the pointer is not over a field.

use std::sync::Arc;

use kirin_core::types::{Spelling, TypeKind};
use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;

use super::grid::Key;
use super::model::Model;
use crate::widgets::layout_bar::{LayoutBarProps, covered};

/// Contents of the layout bar for the selected record.
#[derive(Clone, PartialEq)]
struct Bar {
    total: u64,
    /// Byte range of each field, clamped to `total`.
    spans: Arc<Vec<(u64, u64)>>,
    /// Name (or `(unnamed)`) and type of each field. The detail line shows them.
    labels: Arc<Vec<(String, String)>>,
}

/// Draws the layout bar for the selected record.
///
/// Shows a detail line for the hovered field and a summary of the record's size.
#[component]
pub(crate) fn TypeBar(model: Model) -> impl IntoView {
    let bar = Memo::new(move |_| {
        let (_, def) = model.current()?;
        let (TypeKind::Struct { size, fields } | TypeKind::Union { size, fields }) = &def.kind
        else {
            return None;
        };
        let total = (*size).max(1);
        model.table.with(|table| {
            let spans = fields
                .iter()
                .map(|f| {
                    let length = table.size_of(&f.ty, model.layout).unwrap_or(1).max(1);
                    (
                        f.offset.min(total),
                        f.offset.saturating_add(length).min(total),
                    )
                })
                .collect();
            let labels = fields
                .iter()
                .map(|f| {
                    let name = if f.name.is_empty() {
                        "(unnamed)".to_owned()
                    } else {
                        f.name.clone()
                    };
                    (name, table.declare(&f.ty, "", Spelling::Short))
                })
                .collect();
            Some(Bar {
                total,
                spans: Arc::new(spans),
                labels: Arc::new(labels),
            })
        })
    });
    let selection = move || {
        model.grid.cursor.track();
        model.grid.marks.track();
        model.selection()
    };
    let detail = Signal::derive_local(move || {
        let Some(bar) = bar.get() else {
            return String::new();
        };
        let hover = model.bar_hover.get();
        let selected: Vec<(u64, u64)> = selection()
            .iter()
            .filter_map(|i| bar.spans.get(*i).copied())
            .collect();
        let item = super::grid::marks::item(model.grid.cursor.get());
        let shown = hover.or(item);
        // With several fields selected, a field is named only when it is hovered. Otherwise, the
        // count is shown.
        let line = shown
            .filter(|_| hover.is_some() || selected.len() < 2)
            .and_then(|i| Some((bar.labels.get(i)?, bar.spans.get(i)?)))
            .map(|((name, ty), (start, end))| format!("{name}  ·  {ty}  ·  0x{start:x}–0x{end:x}"));
        line.unwrap_or_else(|| {
            match (
                selected.iter().map(|s| s.0).min(),
                selected.iter().map(|s| s.1).max(),
            ) {
                (Some(start), Some(end)) if selected.len() > 1 => {
                    let count = tr!("types-fields-selected", count = selected.len());
                    format!("{count}  ·  0x{start:x}–0x{end:x}")
                }
                _ => tr!("types-bar-hover"),
            }
        })
    });
    let summary = Signal::derive_local(move || {
        let Some(bar) = bar.get() else {
            return String::new();
        };
        let undefined = bar.total.saturating_sub(covered(&bar.spans));
        if undefined == 0 {
            tr!("type-size-hex", size = format!("{:#x}", bar.total))
        } else {
            tr!(
                "types-bar-size-undefined",
                size = format!("{:#x}", bar.total),
                undefined = format!("{undefined:#x}")
            )
        }
    });
    let total = Signal::derive_local(move || bar.with(|b| b.as_ref().map_or(1, |b| b.total)));
    let spans = Signal::derive_local(move || {
        bar.with(|b| b.as_ref().map_or_else(Vec::new, |b| (*b.spans).clone()))
    });
    let selected = Signal::derive_local(move || selection().into_iter().collect::<Vec<_>>());
    let on_select = UnsyncCallback::new(move |(index, modifiers): (usize, Modifiers)| {
        model.select_cell(
            Key::Item(index),
            None,
            modifiers.shift(),
            modifiers.primary(),
        );
    });
    view! {
        if move || bar.with(Option::is_some) {
            LayoutBar(
                total = total,
                spans = spans,
                selected = selected,
                detail = detail,
                summary = summary,
                hover = model.bar_hover,
                on_select = on_select
            )
        } else {}
    }
}
