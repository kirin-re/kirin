//! Eased scrolling and zooming, driven by frames. The graph and the linear listing both use it.
//!
//! A motion moves from its current value toward a target over a short time and slows as it arrives.
//! When more input comes in during the motion, it heads for the new target from wherever it has got
//! to.
//!
//! A touchpad gesture also coasts on after the fingers lift, at the speed it let go with, the way
//! zgui's own scroll containers do.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use zgui::prelude::*;
use zgui::view::{FrameHandle, TimeoutHandle};
use zgui::vocab::{ScrollDelta, ScrollPhase, Timestamp};

/// Duration of a wheel step or a zoom step.
pub const DURATION: Duration = Duration::from_millis(140);

/// Pause in zoom input after which a zoom settles.
pub const SETTLE: Duration = Duration::from_millis(150);

/// Returns true if content laid out at zoom `laid_out` may still be shown scaled to `zoom` once a
/// zoom settles.
///
/// A zoom in progress only scales what is laid out, which costs no restyle or layout. Past this
/// ratio between the two zooms, scaled text grows too soft, so a settled zoom is laid out again.
pub fn keeps_layout(zoom: f32, laid_out: f32) -> bool {
    (zoom / laid_out).max(laid_out / zoom) <= 1.5
}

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

/// Runs a callback once input pauses for [`SETTLE`]. More input puts it off again.
#[derive(Copy, Clone)]
pub struct Debounce {
    pending: StoredValue<Option<TimeoutHandle>, LocalStorage>,
}

impl Default for Debounce {
    fn default() -> Self {
        Self::new()
    }
}

impl Debounce {
    pub fn new() -> Self {
        Self {
            pending: StoredValue::new_local(None),
        }
    }

    /// Runs `callback` after [`SETTLE`], replacing the callback waiting.
    pub fn after_pause(self, timers: &Timers, callback: impl FnOnce() + 'static) {
        self.pending
            .set_value(Some(timers.set_timeout(SETTLE, callback)));
    }

    /// Drops the callback waiting.
    pub fn cancel(self) {
        let _ = self.pending.try_set_value(None);
    }
}

/// Share of a coast's speed that survives one second, the same as in zgui's scroll containers.
const REMAINING_PER_SECOND: f32 = 0.002;

/// Speed in pixels per second below which a coast stops.
const STOPPED: f32 = 1.0;

/// Time after a gesture's last movement past which its speed no longer holds, in seconds.
///
/// Fingers that rest before they lift let go with nothing.
const STALE: f32 = 0.1;

/// Gap between two events too short to measure a speed over, in seconds.
const COALESCED: f32 = 0.001;

/// Speed of a touchpad gesture, measured from its movements.
#[derive(Copy, Clone, Default)]
struct Flick {
    /// Pixels per second on each axis.
    velocity: [f32; 2],
    last: Option<Duration>,
    /// If true, `velocity` holds a measurement.
    sampled: bool,
}

impl Flick {
    fn measure(&mut self, delta: [f32; 2], at: Duration) {
        let Some(last) = self.last.replace(at) else {
            return;
        };
        let gap = at.saturating_sub(last).as_secs_f32();
        if gap > STALE {
            *self = Self {
                last: Some(at),
                ..Self::default()
            };
            return;
        }
        if gap < COALESCED {
            self.last = Some(last);
            return;
        }
        // The first measurement is taken whole, and each later one is averaged with the speed.
        let weight = if self.sampled { 0.5 } else { 0.0 };
        self.sampled = true;
        self.velocity = std::array::from_fn(|axis| {
            weight * self.velocity[axis] + (1.0 - weight) * delta[axis] / gap
        });
    }

    fn released(&self, at: Duration) -> Option<Coast> {
        let last = self.last?;
        let fresh = self.sampled && at.saturating_sub(last).as_secs_f32() <= STALE;
        let coast = Coast {
            velocity: self.velocity,
        };
        (fresh && !coast.duration().is_zero()).then_some(coast)
    }
}

/// Follows a touchpad gesture, so that the view can coast on once the fingers lift.
///
/// libinput sends nothing after the lift, so the view carries the movement on itself. Where the
/// platform sends momentum events of its own, as macOS does, those move the view instead.
#[derive(Copy, Clone)]
pub struct Inertia {
    flick: StoredValue<Flick, LocalStorage>,
}

impl Default for Inertia {
    fn default() -> Self {
        Self::new()
    }
}

impl Inertia {
    pub fn new() -> Self {
        Self {
            flick: StoredValue::new_local(Flick::default()),
        }
    }

    /// Notes a touchpad scroll of `delta` pixels at `at`.
    ///
    /// # Returns
    ///
    /// Returns the coast to run when this event lifts the fingers with the gesture still moving.
    pub fn follow(self, phase: ScrollPhase, delta: [f32; 2], at: Timestamp) -> Option<Coast> {
        let at = at.since_origin();
        match phase {
            ScrollPhase::Started => {
                self.flick.set_value(Flick::default());
                None
            }
            ScrollPhase::Moved | ScrollPhase::Ended => {
                // A lift usually reports no movement, and measuring it would halve the speed.
                if delta.iter().any(|d| d.abs() >= 0.01) {
                    self.flick.update_value(|f| f.measure(delta, at));
                }
                if phase != ScrollPhase::Ended {
                    return None;
                }
                let coast = self.flick.with_value(|f| f.released(at));
                self.flick.set_value(Flick::default());
                coast
            }
            // Momentum means the platform carries this gesture on itself.
            _ => {
                self.flick.set_value(Flick::default());
                None
            }
        }
    }
}

/// Movement a touchpad gesture keeps after the fingers lift, slowing down exponentially.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Coast {
    /// Pixels per second on each axis at the lift.
    velocity: [f32; 2],
}

impl Coast {
    /// Returns how long the coast lasts before its speed drops below [`STOPPED`].
    fn duration(&self) -> Duration {
        let speed = self.velocity[0].abs().max(self.velocity[1].abs());
        if speed < STOPPED {
            return Duration::ZERO;
        }
        Duration::from_secs_f32((STOPPED / speed).ln() / REMAINING_PER_SECOND.ln())
    }

    /// Returns the distance on each axis travelled `seconds` after the lift.
    ///
    /// This is the integral of the decaying speed, so the distance does not depend on the frame
    /// rate.
    fn travelled(&self, seconds: f32) -> [f32; 2] {
        let share = (1.0 - REMAINING_PER_SECOND.powf(seconds)) / -REMAINING_PER_SECOND.ln();
        self.velocity.map(|v| v * share)
    }

    /// Runs the coast on `tween`, calling `step` each frame with the movement since the last one.
    ///
    /// Any other motion started on `tween`, or a stop, ends the coast.
    pub fn run(self, tween: Tween, timers: &Timers, step: impl Fn([f32; 2]) + 'static) {
        let duration = self.duration();
        let done = Cell::new([0.0f32; 2]);
        tween.run_linear(timers, duration, move |t| {
            let now = self.travelled(duration.as_secs_f32() * t as f32);
            let before = done.replace(now);
            step(std::array::from_fn(|axis| now[axis] - before[axis]));
        });
    }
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
        self.run_linear(timers, duration, move |t| step(ease_out(t)));
    }

    /// Runs `step` once a frame with the share of `duration` that has passed, replacing any
    /// motion running.
    ///
    /// The share goes from just above 0 to exactly 1 at the end.
    pub fn run_linear(self, timers: &Timers, duration: Duration, step: impl Fn(f64) + 'static) {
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
            step(t);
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

    fn stamp(ms: u64) -> Timestamp {
        Timestamp::from_origin(Duration::from_millis(ms))
    }

    // Sends a gesture moving `per_event` pixels down every 10 ms, lifting `rest` ms after the last
    // movement.
    fn flick(per_event: f32, rest: u64) -> Option<Coast> {
        let inertia = Inertia::new();
        inertia.follow(ScrollPhase::Started, [0.0, 0.0], stamp(0));
        for i in 1..=5 {
            inertia.follow(ScrollPhase::Moved, [0.0, per_event], stamp(i * 10));
        }
        inertia.follow(ScrollPhase::Ended, [0.0, 0.0], stamp(50 + rest))
    }

    #[test]
    fn a_flick_coasts_on_at_its_speed_and_stops() {
        let _owner = zgui::reactive::Owner::new();
        let coast = flick(20.0, 5).expect("a moving gesture coasts");
        // 20 px every 10 ms.
        assert!((coast.velocity[1] - 2000.0).abs() < 1.0);
        let total = coast.travelled(coast.duration().as_secs_f32())[1];
        assert!(total > 200.0 && total < 400.0, "{total}");
        assert!(coast.duration() < Duration::from_secs(2));
        let harder = flick(60.0, 5).expect("a moving gesture coasts");
        assert!(harder.travelled(harder.duration().as_secs_f32())[1] > total * 2.0);
    }

    #[test]
    fn fingers_that_rest_before_lifting_let_go_of_nothing() {
        let _owner = zgui::reactive::Owner::new();
        assert_eq!(flick(20.0, 200), None);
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
