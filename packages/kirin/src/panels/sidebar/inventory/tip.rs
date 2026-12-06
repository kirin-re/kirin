//! A single tooltip shared by every Inventory row, which a row asks for when the pointer rests on
//! it.
//!
//! A tooltip component on each row would cost a hover tracker and an overlay per row, and scrolling
//! a list of 100,000 entries builds dozens of rows at every step. One shared bubble, placed under
//! the row it describes, costs nothing until it appears.

use std::time::Duration;

use zgui::prelude::*;
use zgui::view::TimeoutHandle;

/// The time the pointer rests on a row before its tooltip shows.
const DELAY: Duration = Duration::from_millis(600);

/// The tooltip text and its position in the groups' area, in CSS pixels.
#[derive(Clone, PartialEq)]
pub struct Shown {
    pub text: String,
    pub top: f32,
    pub left: f32,
}

#[derive(Copy, Clone)]
pub struct Tip {
    pub shown: RwSignal<Option<Shown>, LocalStorage>,
    /// The area the bubble is placed in.
    pub area: NodeRef,
    timers: StoredValue<Option<Timers>, LocalStorage>,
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

    /// Shows `text` under `row` after a moment, once the pointer rests on it.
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
            // Under the row, or above it near the bottom.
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

    /// Hides the tooltip, or keeps it from showing if it has not shown yet.
    pub fn leave(self) {
        let _ = self.pending.try_set_value(None);
        if self.shown.try_with_untracked(Option::is_some) == Some(true) {
            self.shown.set(None);
        }
    }
}

/// Shows the tooltip bubble, placed in the area.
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
