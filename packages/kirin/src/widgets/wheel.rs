//! These constants set how far one wheel notch scrolls a listing and zooms a view.

use zgui::vocab::ScrollDelta;

/// Number of rows that one wheel notch scrolls a listing.
pub const ROWS_PER_LINE: f32 = 3.0;

/// Natural logarithm of the zoom factor for one wheel notch (about 15 %).
const ZOOM_PER_NOTCH: f32 = 0.14;

/// Touchpad movement in CSS pixels that zooms by the same amount as one wheel notch.
const PIXELS_PER_NOTCH: f32 = 40.0;

/// Returns the zoom factor that a Ctrl+wheel event requests.
///
/// Scrolling up gives a factor above 1, which zooms in.
pub fn zoom(delta: &ScrollDelta) -> f32 {
    let notches = match *delta {
        ScrollDelta::Lines { y, .. } => y,
        ScrollDelta::Pixels(size) => size.height.0 / PIXELS_PER_NOTCH,
        _ => 0.0,
    };
    (-notches * ZOOM_PER_NOTCH).exp()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_notch_up_zooms_in_and_down_out_by_the_same_ratio() {
        let up = zoom(&ScrollDelta::Lines { x: 0.0, y: -1.0 });
        let down = zoom(&ScrollDelta::Lines { x: 0.0, y: 1.0 });
        assert!(up > 1.1 && up < 1.2);
        assert!((up * down - 1.0).abs() < 1e-6);
    }
}
