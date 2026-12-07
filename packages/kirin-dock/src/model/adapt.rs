//! Collapses the side docks as the window gets narrower, and opens them again as it widens.
//!
//! Below [`NARROW`] the right dock collapses, and below [`NARROWEST`] the left one does too. A dock
//! collapsed this way opens again once the window is wide enough, unless the user has opened or
//! closed it in the meantime. The user's choice always wins over the automatic one.

use crate::model::place::Side;

/// Narrower than this, the right dock collapses.
pub const NARROW: f32 = 1040.0;
/// Narrower than this, the left dock collapses too.
pub const NARROWEST: f32 = 720.0;

/// The sides that collapse, in the order they do.
const SIDES: [Side; 2] = [Side::Right, Side::Left];

/// State of the automatic collapsing, kept between window sizes.
#[derive(Clone, Default, Debug)]
pub struct Adapt {
    /// Which side (by `SIDES`) was collapsed automatically and is still waiting to open again.
    auto: [bool; 2],
    /// Number of sides the last width collapsed, or `None` before the first width.
    level: Option<usize>,
}

impl Adapt {
    /// Takes a new window width and returns the sides to open or collapse.
    ///
    /// `open` says whether a side is open now. Each pair holds a side and `true` to open it or
    /// `false` to collapse it.
    pub fn step(&mut self, width: f32, open: impl Fn(Side) -> bool) -> Vec<(Side, bool)> {
        let level = if width < NARROWEST {
            2
        } else if width < NARROW {
            1
        } else {
            0
        };
        let mut out = Vec::new();
        for (index, side) in SIDES.into_iter().enumerate() {
            let open = open(side);
            // Opened by hand since: the user's choice stands.
            if self.auto[index] && open {
                self.auto[index] = false;
            }
            let was_compact = self.level.is_some_and(|l| l > index);
            let compact = level > index;
            if compact && !was_compact && open {
                out.push((side, false));
                self.auto[index] = true;
            } else if !compact && was_compact && self.auto[index] {
                if !open {
                    out.push((side, true));
                }
                self.auto[index] = false;
            }
        }
        self.level = Some(level);
        out
    }

    /// Forgets an automatic collapse of `side`: the user toggled it.
    pub fn forget(&mut self, side: Side) {
        if let Some(index) = SIDES.iter().position(|s| *s == side) {
            self.auto[index] = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs one step against `open`, applying what it answers.
    fn run(adapt: &mut Adapt, width: f32, open: &mut [bool; 3]) {
        let index = |side: Side| Side::ALL.iter().position(|s| *s == side).unwrap();
        let snapshot = *open;
        for (side, to) in adapt.step(width, |side| snapshot[index(side)]) {
            open[index(side)] = to;
        }
    }

    const LEFT: usize = 0;
    const RIGHT: usize = 1;

    #[test]
    fn narrowing_collapses_right_then_left_and_widening_reopens_them() {
        let mut adapt = Adapt::default();
        let mut open = [true; 3];
        run(&mut adapt, 1400.0, &mut open);
        assert_eq!(open, [true; 3]);
        run(&mut adapt, 900.0, &mut open);
        assert!(!open[RIGHT] && open[LEFT]);
        run(&mut adapt, 600.0, &mut open);
        assert!(!open[RIGHT] && !open[LEFT]);
        run(&mut adapt, 1200.0, &mut open);
        assert_eq!(open, [true; 3]);
    }

    #[test]
    fn a_first_narrow_width_collapses_at_once() {
        let mut adapt = Adapt::default();
        let mut open = [true; 3];
        run(&mut adapt, 600.0, &mut open);
        assert!(!open[RIGHT] && !open[LEFT]);
    }

    #[test]
    fn a_dock_opened_by_hand_is_not_touched_when_widening() {
        let mut adapt = Adapt::default();
        let mut open = [true; 3];
        run(&mut adapt, 900.0, &mut open);
        open[RIGHT] = true; // the user reopens it
        run(&mut adapt, 950.0, &mut open);
        assert!(open[RIGHT]);
        open[RIGHT] = false; // and closes it again
        run(&mut adapt, 1200.0, &mut open);
        assert!(!open[RIGHT], "closed by hand, it stays closed");
    }

    #[test]
    fn a_forgotten_collapse_stays() {
        let mut adapt = Adapt::default();
        let mut open = [true; 3];
        run(&mut adapt, 900.0, &mut open);
        adapt.forget(Side::Right);
        run(&mut adapt, 1200.0, &mut open);
        assert!(!open[RIGHT]);
    }

    #[test]
    fn a_closed_dock_is_not_collapsed_twice() {
        let mut adapt = Adapt::default();
        let mut open = [true, false, true];
        run(&mut adapt, 900.0, &mut open);
        run(&mut adapt, 1200.0, &mut open);
        assert!(!open[RIGHT], "it was closed before narrowing");
    }
}
