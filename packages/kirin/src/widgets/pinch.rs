//! Converts touchpad pinch gestures into zoom factors for every zoomable view.
//!
//! GPUI reports the `delta` of each update as the change in the absolute gesture scale
//! (`new - previous`, starting from 1), not as a ratio. Multiplying the zoom by `1 + delta`
//! would therefore overshoot over a long pinch. [`Pinch`] tracks the gesture scale and yields
//! the ratio for each event instead, so a pinch to twice the size zooms by exactly 2.

use gpui_kit::*;

/// Tracks the scale of the pinch gesture in progress.
#[derive(Default)]
pub struct Pinch {
    /// Scale of the current gesture so far, or `None` when no gesture is in progress.
    scale: Option<f32>,
}

impl Pinch {
    /// Returns the factor to multiply the zoom by for `event`.
    ///
    /// Returns `None` if the event does not change the zoom.
    pub fn factor(&mut self, event: &PinchEvent) -> Option<f32> {
        self.step(event.phase, event.delta)
    }

    fn step(&mut self, phase: TouchPhase, delta: f32) -> Option<f32> {
        match phase {
            TouchPhase::Started => {
                self.scale = Some(1.);
                None
            }
            TouchPhase::Moved => {
                let previous = self.scale.unwrap_or(1.);
                let scale = (previous + delta).max(0.05);
                self.scale = Some(scale);
                let factor = scale / previous;
                (factor.is_finite() && factor != 1.).then_some(factor)
            }
            TouchPhase::Ended => {
                self.scale = None;
                None
            }

            // The system took over the gesture, so undo the zoom it applied so far.
            TouchPhase::Cancelled => {
                let scale = self.scale.take()?;
                (scale != 1.).then_some(1. / scale)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[core::prelude::v1::test]
    fn a_pinch_zooms_by_its_overall_scale() {
        let mut pinch = Pinch::default();
        assert_eq!(pinch.step(TouchPhase::Started, 0.), None);
        let mut zoom = 1.;

        for _ in 0..10 {
            zoom *= pinch.step(TouchPhase::Moved, 0.1).unwrap();
        }

        // Ten updates of +0.1 reach scale 2, not 1.1^10 ≈ 2.59.
        assert!((zoom - 2.).abs() < 1e-4, "{zoom}");
        assert_eq!(pinch.step(TouchPhase::Ended, 0.), None);
    }

    #[core::prelude::v1::test]
    fn a_cancelled_pinch_restores_the_zoom() {
        let mut pinch = Pinch::default();
        pinch.step(TouchPhase::Started, 0.);
        let mut zoom = 1.;
        zoom *= pinch.step(TouchPhase::Moved, -0.25).unwrap();
        zoom *= pinch.step(TouchPhase::Cancelled, 0.).unwrap();
        assert!((zoom - 1.).abs() < 1e-5, "{zoom}");
        assert_eq!(pinch.step(TouchPhase::Cancelled, 0.), None);
    }
}
