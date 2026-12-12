//! Tooltip shared by every Inventory row.
//!
//! Every Inventory row uses one shared tooltip. A row shows it when the pointer rests on the row.
//!
//! A tooltip component on each row would add a hover tracker and an overlay to every row. Scrolling
//! a list of 100,000 entries builds dozens of rows at each step, so those costs add up. A single
//! bubble placed under the row that it describes costs nothing until it appears.

use std::time::Duration;

use zgui::prelude::*;
use zgui::view::TimeoutHandle;

/// Time that the pointer must rest on a row before its tooltip appears.
const DELAY: Duration = Duration::from_millis(600);

/// Tooltip on screen. `top` and `left` are in CSS pixels relative to the area of the groups.
#[derive(Clone, PartialEq)]
pub struct Shown {
    pub text: String,
    pub top: f32,
    pub left: f32,
}

/// Shared tooltip of the Inventory. Rows call `enter` and `leave` as the pointer moves over them.
#[derive(Copy, Clone)]
pub struct Tip {
    pub shown: RwSignal<Option<Shown>, LocalStorage>,
    /// Area in which the bubble is placed.
    pub area: NodeRef,
    timers: StoredValue<Option<Timers>, LocalStorage>,
    /// Timeout that will show the tooltip.
    pending: StoredValue<Option<TimeoutHandle>, LocalStorage>,
}

impl Tip {
    /// Creates a tip for the current window. Create it in a component.
    pub fn new() -> Self {
        Self {
            shown: RwSignal::new_local(None),
            area: NodeRef::new(),
            timers: StoredValue::new_local(Timers::current()),
            pending: StoredValue::new_local(None),
        }
    }

    /// Shows `text` under `row` after the pointer has rested on it for a moment.
    pub fn enter(self, row: NodeRef, text: String) {
        self.leave();
        let Some(timers) = self.timers.get_value() else {
            return;
        };
        let handle = timers.set_timeout(DELAY, move || {
            let (Some(row), Some(area)) = (row.window_bounds(), self.area.window_bounds()) else {
                return;
            };
            let scale = self.area.scale();
            let scale = if scale > 0. { scale } else { 1. };
            let bottom = (row.origin.y.0 + row.size.height.0 - area.origin.y.0) / scale;
            let height = area.size.height.0 / scale;
            // The bubble goes under the row, or above it when there is no room below.
            let top = if bottom + 32. > height {
                (row.origin.y.0 - area.origin.y.0) / scale - 30.
            } else {
                bottom + 4.
            };
            let left = ((row.origin.x.0 - area.origin.x.0) / scale + 24.).max(4.);
            let _ = self.shown.try_set(Some(Shown { text, top, left }));
        });
        self.pending.set_value(Some(handle));
    }

    /// Hides the tooltip. If it has not appeared yet, cancels the pending show.
    pub fn leave(self) {
        let _ = self.pending.try_set_value(None);
        if self.shown.try_with_untracked(Option::is_some) == Some(true) {
            self.shown.set(None);
        }
    }
}

/// Renders the tooltip bubble while a tooltip is shown.
#[component]
pub fn TipBubble(tip: Tip) -> impl IntoView {
    view! {
        {move || tip.shown.get().map(|shown| view! {
            box(
                class = "kirin-inventory__tip-bubble",
                a11y:role = Role::Tooltip,
                style:top = format!("{}px", shown.top),
                style:left = format!("{}px", shown.left)
            ) {
                text {{shown.text}}
            }
        })}
    }
}
