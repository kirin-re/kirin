//! Proportional byte-range bar with hover inspection and selection outlines.

use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;

/// Draws a horizontal bar of byte `spans` within `total` bytes.
#[component]
pub fn LayoutBar(
    #[prop(into)] total: Signal<u64, LocalStorage>,
    #[prop(into)] spans: Signal<Vec<(u64, u64)>, LocalStorage>,
    #[prop(into)] selected: Signal<Vec<usize>, LocalStorage>,
    #[prop(into)] detail: Signal<String, LocalStorage>,
    #[prop(into)] summary: Signal<String, LocalStorage>,
    hover: RwSignal<Option<usize>, LocalStorage>,
    on_select: UnsyncCallback<(usize, Modifiers)>,
) -> impl IntoView {
    install_stylesheet("kirin-layout-bar", include_str!("layout_bar.css"));
    let track = NodeRef::new();
    let at = move |x: f32| -> Option<usize> {
        let bounds = track.window_bounds()?;
        let width = bounds.size.width.0.max(1.0);
        let fraction = (x * track.scale() - bounds.origin.x.0) / width;
        let total = total.get_untracked();
        spans.with_untracked(|s| hit(s, total, fraction))
    };
    let parts = move || {
        let total = total.get();
        spans.with(|s| {
            s.iter()
                .enumerate()
                .map(|(i, span)| (i, *span, total))
                .collect::<Vec<_>>()
        })
    };
    view! {
        column(class = "kirin-layout-bar") {
            box(
                class = "kirin-layout-bar__track",
                node_ref = track,
                on:pointer_move = move |ev| {
                    let found = at(ev.position.x.0);
                    if hover.get_untracked() != found {
                        hover.set(found);
                    }
                },
                on:pointer_leave = move |_| {
                    if hover.get_untracked().is_some() {
                        hover.set(None);
                    }
                },
                on:pointer_down = move |ev| {
                    if ev.button == Some(PointerButton::Primary)
                        && let Some(index) = at(ev.position.x.0)
                    {
                        on_select.run((index, ev.modifiers));
                        ev.prevent_default();
                    }
                }
            ) {
                for part in move || parts(), key = |part: &(usize, (u64, u64), u64)| *part {
                    box(
                        class = "kirin-layout-bar__span",
                        class:odd = part.0 % 2 == 1,
                        class:first = part.1.0 == 0,
                        style:left = percent(part.1.0, part.2),
                        style:width = percent(part.1.1.max(part.1.0) - part.1.0, part.2)
                    )
                }
                for part in move || {
                    let selected = selected.get();
                    parts()
                        .into_iter()
                        .filter(|(i, _, _)| selected.contains(i))
                        .collect::<Vec<_>>()
                }, key = |part: &(usize, (u64, u64), u64)| *part {
                    box(
                        class = "kirin-layout-bar__outline",
                        style:left = percent(part.1.0, part.2),
                        style:width = percent(part.1.1.max(part.1.0) - part.1.0, part.2)
                    )
                }
            }
            row(class = "kirin-layout-bar__line") {
                text(class = "kirin-layout-bar__detail") {{move || detail.get()}}
                text(class = "kirin-layout-bar__summary") {{move || summary.get()}}
            }
        }
    }
}

fn percent(value: u64, total: u64) -> String {
    format!("{}%", value as f64 * 100.0 / total.max(1) as f64)
}

/// Returns the index of the narrowest span under `fraction` of the bar.
///
/// Returns `None` when no span covers that point. Overlapping spans can place a narrow entry under
/// a wide one, so returning the narrowest lets the user reach it.
pub fn hit(spans: &[(u64, u64)], total: u64, fraction: f32) -> Option<usize> {
    let at = (fraction.clamp(0., 1.) * total as f32) as u64;
    spans
        .iter()
        .enumerate()
        .filter(|(_, (start, end))| *start <= at && at < (*end).max(start + 1))
        .min_by_key(|(_, (start, end))| end - start)
        .map(|(i, _)| i)
}

/// Returns the number of bytes that at least one span covers.
pub fn covered(spans: &[(u64, u64)]) -> u64 {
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

    #[test]
    fn overlapping_spans_count_once() {
        assert_eq!(covered(&[(0, 4), (2, 6), (8, 10)]), 8);
        assert_eq!(covered(&[]), 0);
    }

    #[test]
    fn the_narrowest_span_under_the_pointer_wins() {
        let spans = [(0, 16), (0, 2)];
        assert_eq!(hit(&spans, 16, 0.05), Some(1));
        assert_eq!(hit(&spans, 16, 0.5), Some(0));
        assert_eq!(hit(&[(4, 8)], 16, 0.0), None);
    }
}
