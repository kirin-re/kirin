//! Bar that draws the fields of a record to scale.
//!
//! Each field is painted as a span. Bytes that no field covers are left blank, and selected fields
//! are outlined. The line below the bar describes the field under the pointer, or the field at the
//! cursor if the pointer is not over a field.

use std::sync::Arc;

use kirin_core::types::{Spelling, TypeKind};
use zgui::prelude::*;

use super::grid::Key;
use super::model::Model;

/// Contents of the layout bar for the selected record.
#[derive(Clone, PartialEq)]
struct Bar {
    total: u64,
    /// Byte range of each field, clamped to `total`.
    spans: Arc<Vec<(u64, u64)>>,
    /// Name (or `(unnamed)`) and type of each field. The detail line shows them.
    labels: Arc<Vec<(String, String)>>,
}

/// Draws the layout bar of the selected record.
///
/// The bar shows a line for the field under the pointer and a summary of the size of the record.
#[component]
pub(crate) fn LayoutBar(model: Model) -> impl IntoView {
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
    let track = NodeRef::new();
    let selection = move || {
        model.grid.cursor.track();
        model.grid.marks.track();
        model.selection()
    };
    let detail = move || {
        let bar = bar.get()?;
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
        Some(line.unwrap_or_else(|| {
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
        }))
    };
    let summary = move || {
        let bar = bar.get()?;
        let undefined = bar.total.saturating_sub(covered(&bar.spans));
        Some(if undefined == 0 {
            tr!("type-size-hex", size = format!("{:#x}", bar.total))
        } else {
            tr!(
                "types-bar-size-undefined",
                size = format!("{:#x}", bar.total),
                undefined = format!("{undefined:#x}")
            )
        })
    };
    let at = move |x: f32| -> Option<usize> {
        let bounds = track.window_bounds()?;
        let width = bounds.size.width.0.max(1.0);
        let fraction = (x * track.scale() - bounds.origin.x.0) / width;
        bar.with_untracked(|b| b.as_ref().and_then(|b| hit(&b.spans, b.total, fraction)))
    };
    let spans = move || {
        let bar = bar.get();
        bar.map(|b| {
            b.spans
                .iter()
                .enumerate()
                .map(|(i, span)| (i, *span, b.total))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default()
    };
    view! {
        if move || bar.with(Option::is_some) {
        column(class = "kirin-types-bar") {
            box(
                class = "kirin-types-bar-track",
                node_ref = track,
                on:pointer_move = move |ev| {
                    let found = at(ev.position.x.0);
                    if model.bar_hover.get_untracked() != found {
                        model.bar_hover.set(found);
                    }
                },
                on:pointer_leave = move |_| {
                    if model.bar_hover.get_untracked().is_some() {
                        model.bar_hover.set(None);
                    }
                },
                on:pointer_down = move |ev| {
                    if ev.button == Some(PointerButton::Primary)
                        && let Some(index) = at(ev.position.x.0)
                    {
                        let modifiers = ev.modifiers;
                        model.select_cell(Key::Item(index), None, modifiers.shift(), modifiers.primary());
                        ev.prevent_default();
                    }
                }
            ) {
                for part in move || spans(), key = |part: &(usize, (u64, u64), u64)| *part {
                    box(
                        class = "kirin-types-bar-span",
                        class:odd = part.0 % 2 == 1,
                        class:first = part.1.0 == 0,
                        style:left = percent(part.1.0, part.2),
                        style:width = percent(part.1.1.max(part.1.0) - part.1.0, part.2)
                    )
                }
                for part in move || {
                    let selected = selection();
                    spans().into_iter().filter(|(i, _, _)| selected.contains(i)).collect::<Vec<_>>()
                }, key = |part: &(usize, (u64, u64), u64)| *part {
                    box(
                        class = "kirin-types-bar-outline",
                        style:left = percent(part.1.0, part.2),
                        style:width = percent(part.1.1.max(part.1.0) - part.1.0, part.2)
                    )
                }
            }
            row(class = "kirin-types-bar-line") {
                text(class = "kirin-types-bar-detail") {{move || detail().unwrap_or_default()}}
                text(class = "kirin-types-bar-summary") {{move || summary().unwrap_or_default()}}
            }
        }
        } else {}
    }
}

fn percent(value: u64, total: u64) -> String {
    format!("{}%", value as f64 * 100.0 / total.max(1) as f64)
}

/// Returns the index of the narrowest span under `fraction` of the bar.
///
/// Returns `None` when no span covers that point. The members of a union overlap, so a small member
/// can be under a wide one. Returning the narrowest span lets the user reach the small member.
fn hit(spans: &[(u64, u64)], total: u64, fraction: f32) -> Option<usize> {
    let at = (fraction.clamp(0., 1.) * total as f32) as u64;
    spans
        .iter()
        .enumerate()
        .filter(|(_, (start, end))| *start <= at && at < (*end).max(start + 1))
        .min_by_key(|(_, (start, end))| end - start)
        .map(|(i, _)| i)
}

/// Returns the number of bytes that at least one span covers.
fn covered(spans: &[(u64, u64)]) -> u64 {
    let mut sorted: Vec<_> = spans.to_vec();
    sorted.sort();
    let (mut total, mut reach) = (0u64, 0u64);
    for (start, end) in sorted {
        let start = start.max(reach);
        if end > start {
            total += end - start;
            reach = end;
        }
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;

    #[core::prelude::v1::test]
    fn overlapping_spans_count_once() {
        assert_eq!(covered(&[(0, 4), (2, 6), (8, 10)]), 8);
        assert_eq!(covered(&[]), 0);
    }

    #[core::prelude::v1::test]
    fn the_narrowest_span_under_the_pointer_wins() {
        // A union with a wide member over a narrow one.
        let spans = [(0, 16), (0, 2)];
        assert_eq!(hit(&spans, 16, 0.05), Some(1));
        assert_eq!(hit(&spans, 16, 0.5), Some(0));
        assert_eq!(hit(&[(4, 8)], 16, 0.0), None);
    }
}
