//! Draws the dividers that resize the dock, both between split children and at the edges of side
//! docks.

use zgui::prelude::*;
use zgui::{component, view};

use crate::model::geometry::{Divider, DividerKey};
use crate::model::place::Side;
use crate::model::tree::Axis;
use crate::view::area::Area;

/// Distance in CSS pixels that one arrow key moves a boundary.
const KEY_STEP: f32 = 16.0;

/// The state a divider drag started from.
#[derive(Clone)]
enum Start {
    /// A split's child shares, the minimum size of each child, and the split's length in pixels.
    Split(Vec<f64>, Vec<f64>, f64),
    /// A side dock's size, and the most it may be.
    Side(f32, f32),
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
    let size = area.size;
    let line = Memo::new(move |_| divider().map(|d| d.line.css(size.get())));
    let side = move |edge: usize| line.with(|l| l.as_ref().map(|l| l[edge].clone()));
    let start = StoredValue::new_local(None::<(f32, Start)>);

    // What a drag starts from, measured now.
    let begin = move || -> Option<Start> {
        let d = now()?;
        let field = area.field_px()?;
        let size = (field.w, field.h);
        Some(match key {
            DividerKey::Split(split, _) => {
                let (shares, mins) = dock.shares(split)?;
                let [_, _, w, h] = d.area.resolve((f64::from(size.0), f64::from(size.1)));
                let length = if d.axis == Axis::Row { w } else { h };
                Start::Split(shares, mins, length)
            }
            DividerKey::Side(side) => Start::Side(
                dock.state.with_untracked(|s| s.side(side).size),
                dock.max_side(side, size),
            ),
        })
    };
    // Moves the boundary `delta` pixels from where `from` had it.
    let apply = move |from: &Start, delta: f32| match (key, from) {
        (DividerKey::Split(split, index), Start::Split(shares, mins, length)) => {
            dock.resize(
                split,
                moved(
                    shares,
                    mins,
                    index,
                    f64::from(delta) / length.max(1.0),
                    *length,
                ),
            );
        }
        (DividerKey::Side(side), Start::Side(size, max)) => {
            let grow = match side {
                Side::Left => delta,
                Side::Right | Side::Bottom => -delta,
            };
            let min = crate::dock::MIN_SIDE.min(*max);
            dock.set_side_size(side, (size + grow).clamp(min, *max));
        }
        _ => {}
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

/// Returns the shares after moving the divider following child `index` by `delta`.
///
/// Neither neighbour goes below its minimum. A child that is itself split has a minimum equal to
/// the space all of its children need.
fn moved(sizes: &[f64], mins: &[f64], index: usize, delta: f64, length: f64) -> Vec<f64> {
    let mut sizes = sizes.to_vec();
    let pair = sizes[index] + sizes[index + 1];
    let (low, high) = (
        mins[index] / length.max(1.0),
        pair - mins[index + 1] / length.max(1.0),
    );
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
        let sizes = [0.5, 0.5];
        let mins = [100.0, 100.0];
        assert_eq!(moved(&sizes, &mins, 0, 0.1, 1000.0), [0.6, 0.4]);
        let far = moved(&sizes, &mins, 0, 0.9, 1000.0);
        assert!((far[0] - 0.9).abs() < 1e-9 && (far[1] - 0.1).abs() < 1e-9);
        let back = moved(&sizes, &mins, 0, -0.9, 1000.0);
        assert!((back[0] - 0.1).abs() < 1e-9);
        // Too small for both: nothing moves.
        assert_eq!(moved(&sizes, &mins, 0, 0.1, 150.0), [0.5, 0.5]);
    }
}
