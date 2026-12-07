//! Draws the dividers between the children of splits, which resize them.

use zgui::prelude::*;
use zgui::{component, view};

use crate::model::geometry::{Divider, DividerKey};
use crate::model::tree::Axis;
use crate::view::area::Area;

/// Distance in CSS pixels that one arrow key moves a boundary.
const KEY_STEP: f32 = 16.0;

/// The lengths of a split's children when a divider drag started, and the minimum of each.
#[derive(Clone)]
struct Start {
    lengths: Vec<f64>,
    mins: Vec<f64>,
}

/// Shows the boundary `key`, which trades room between its two neighbours.
///
/// Dragging it moves nothing else in the dock. The arrow keys move it in steps.
#[component]
pub fn Splitter(area: Area, key: DividerKey) -> impl IntoView {
    let dock = area.dock;
    let divider = move || dock.arranged.with(|a| a.divider(key).copied());
    // The divider as it is now, for the handlers.
    let now = move || dock.arranged.with_untracked(|a| a.divider(key).copied());
    let row = move || divider().is_some_and(|d| d.axis == Axis::Row);
    let line = Memo::new(move |_| divider().map(|d| d.line.css()));
    let side = move |edge: usize| line.with(|l| l.as_ref().map(|l| l[edge].clone()));
    let start = StoredValue::new_local(None::<(f32, Start)>);

    // What a drag starts from, measured now.
    let begin = move || -> Option<Start> {
        let (lengths, mins) = dock.lengths(key.split)?;
        Some(Start { lengths, mins })
    };
    // Moves the boundary `delta` pixels from where `from` had it.
    let apply = move |from: &Start, delta: f32| {
        dock.resize(
            key.split,
            moved(&from.lengths, &from.mins, key.index, f64::from(delta)),
        );
    };
    let along = move |d: Option<Divider>, x: f32, y: f32| {
        if d.is_some_and(|d| d.axis == Axis::Row) {
            x
        } else {
            y
        }
    };

    view! {
        control(
            class = "kd-splitter",
            tabindex = Focus::Sequential,
            a11y:role = {Role::Splitter},
            a11y:label = "Resize",
            attr:data-axis = move || Some(if row() { "row" } else { "column" }.to_owned()),
            style:left = move || side(0),
            style:top = move || side(1),
            style:width = move || if row() { None } else { side(2) },
            style:height = move || if row() { side(3) } else { None },
            on:pointer_down = move |ev| {
                if ev.button != Some(PointerButton::Primary) {
                    return;
                }
                let Some(from) = begin() else { return };
                ev.capture_pointer();
                ev.prevent_default();
                start.set_value(Some((along(now(), ev.position.x.0, ev.position.y.0), from)));
                area.gesture.set(true);
            },
            on:pointer_move = move |ev| {
                let Some((at, from)) = start.get_value() else { return };
                let to = along(now(), ev.position.x.0, ev.position.y.0);
                apply(&from, to - at);
            },
            on:pointer_up = move |ev| {
                if start.get_value().is_some() {
                    start.set_value(None);
                    ev.release_pointer();
                    area.gesture.set(false);
                }
            },
            on:pointer_cancel = move |ev| {
                start.set_value(None);
                ev.release_pointer();
                area.gesture.set(false);
            },
            on:key_down = move |ev| {
                let (back, ahead) = if now().is_some_and(|d| d.axis == Axis::Row) {
                    (NamedKey::ArrowLeft, NamedKey::ArrowRight)
                } else {
                    (NamedKey::ArrowUp, NamedKey::ArrowDown)
                };
                let step = match &ev.key {
                    Key::Named(key) if *key == back => -KEY_STEP,
                    Key::Named(key) if *key == ahead => KEY_STEP,
                    _ => return,
                };
                ev.prevent_default();
                ev.stop_propagation();
                if let Some(from) = begin() {
                    apply(&from, step);
                }
            }
        ) {
            box(class = "kd-splitter__line")
        }
    }
}

/// Returns the lengths after moving the divider following child `index` by `delta` pixels.
///
/// Neither neighbour goes below its minimum. A child that is itself split has a minimum equal to
/// the space all of its children need.
fn moved(sizes: &[f64], mins: &[f64], index: usize, delta: f64) -> Vec<f64> {
    let mut sizes = sizes.to_vec();
    let pair = sizes[index] + sizes[index + 1];
    let (low, high) = (mins[index], pair - mins[index + 1]);
    if low <= high {
        sizes[index] = (sizes[index] + delta).clamp(low, high);
        sizes[index + 1] = pair - sizes[index];
    }
    sizes
}

#[cfg(test)]
mod tests {
    use super::moved;

    #[test]
    fn moving_a_boundary_keeps_both_neighbours_above_their_minimum() {
        let mins = [100.0, 100.0];
        assert_eq!(moved(&[500.0, 500.0], &mins, 0, 100.0), [600.0, 400.0]);
        assert_eq!(moved(&[500.0, 500.0], &mins, 0, 900.0), [900.0, 100.0]);
        assert_eq!(moved(&[500.0, 500.0], &mins, 0, -900.0), [100.0, 900.0]);
        // Too small for both: nothing moves.
        assert_eq!(moved(&[75.0, 75.0], &mins, 0, 10.0), [75.0, 75.0]);
    }
}
