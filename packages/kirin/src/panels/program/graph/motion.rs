//! Eased scrolling and zooming, driven by frames. The graph and the linear listing both use it.
//!
//! A motion moves from its current value toward a target over a short time and slows as it arrives.
//! When more input comes in during the motion, it heads for the new target from wherever it has got
//! to.

use std::rc::Rc;
use std::time::Duration;

use zgui::prelude::*;
use zgui::view::FrameHandle;
use zgui::vocab::{ScrollDelta, ScrollPhase, Timestamp};

/// Duration of a wheel step or a zoom step.
pub const DURATION: Duration = Duration::from_millis(140);

/// Returns the ease-out cubic of `t`: quick to start, gentle to arrive.
pub fn ease_out(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// Returns true if `delta` is a step from a notched wheel, which animates.
///
/// A touchpad's continuous scrolling follows the fingers directly, so it does not animate.
pub fn stepped(delta: &ScrollDelta, phase: ScrollPhase) -> bool {
    matches!(delta, ScrollDelta::Lines { .. }) || phase == ScrollPhase::Discrete
}

/// One motion at a time: starting another replaces it.
#[derive(Copy, Clone)]
pub struct Tween {
    frame: StoredValue<Option<FrameHandle>, LocalStorage>,
    /// Bumped by every start and stop, so a superseded motion's frames do nothing.
    generation: StoredValue<u64, LocalStorage>,
}

impl Default for Tween {
    fn default() -> Self {
        Self::new()
    }
}

impl Tween {
    pub fn new() -> Self {
        Self {
            frame: StoredValue::new_local(None),
            generation: StoredValue::new_local(0),
        }
    }

    /// Returns true while a motion runs.
    pub fn running(self) -> bool {
        self.frame.try_with_value(Option::is_some).unwrap_or(false)
    }

    /// Stops the motion where it is.
    pub fn stop(self) {
        let _ = self.generation.try_update_value(|g| *g += 1);
        let _ = self.frame.try_set_value(None);
    }

    /// Runs `step` once a frame with the eased progress, replacing any motion running.
    ///
    /// Progress goes from just above 0 to exactly 1 at the end.
    pub fn run(self, timers: &Timers, duration: Duration, step: impl Fn(f64) + 'static) {
        self.stop();
        let generation = self.generation.get_value();
        self.tick(timers.clone(), None, duration, generation, Rc::new(step));
    }

    fn tick(
        self,
        timers: Timers,
        start: Option<Timestamp>,
        duration: Duration,
        generation: u64,
        step: Rc<dyn Fn(f64)>,
    ) {
        let next = timers.clone();
        let handle = timers.request_frame(move |at| {
            if self.generation.try_get_value() != Some(generation) {
                return;
            }
            // The first frame already moves a frame's worth.
            let start = start.unwrap_or_else(|| {
                Timestamp::from_origin(at.since_origin().saturating_sub(Duration::from_millis(8)))
            });
            let t = at.saturating_since(start).as_secs_f64() / duration.as_secs_f64().max(1e-3);
            if t >= 1.0 {
                let _ = self.frame.try_set_value(None);
                step(1.0);
                return;
            }
            step(ease_out(t));
            self.tick(next, Some(start), duration, generation, step);
        });
        let _ = self.frame.try_set_value(Some(handle));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn easing_starts_quickly_and_lands_exactly() {
        assert_eq!(ease_out(0.0), 0.0);
        assert_eq!(ease_out(1.0), 1.0);
        assert!(ease_out(0.25) > 0.5);
        assert_eq!(ease_out(2.0), 1.0);
    }

    #[test]
    fn wheels_step_and_touchpads_follow() {
        let lines = ScrollDelta::Lines { x: 0.0, y: 3.0 };
        assert!(stepped(&lines, ScrollPhase::Moved));
        let pixels = ScrollDelta::Pixels(zgui::geom::Size::new(
            zgui::geom::CssPx(0.0),
            zgui::geom::CssPx(4.0),
        ));
        assert!(!stepped(&pixels, ScrollPhase::Moved));
        assert!(stepped(&pixels, ScrollPhase::Discrete));
    }
}
