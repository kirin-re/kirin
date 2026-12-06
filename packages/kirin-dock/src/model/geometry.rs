//! Turns the layout into rectangles.
//!
//! Side docks have sizes in pixels, and the center takes the remaining space. Splits divide their
//! space in fractions, so each edge is a fraction of the dock plus a number of pixels, which
//! [`Lin`] represents. The arrangement depends only on the layout. The views resolve it against the
//! dock's measured size, so resizing the window does not need a new arrangement.
//!
//! Styling the rectangles with `calc()` would avoid resolving them at all, but zgui's layout engine
//! loses track of a `calc()` value that transitions. They are styled in pixels instead.

use std::ops::{Add, Mul, Sub};

use crate::PanelId;
use crate::model::place::{Region, Side};
use crate::model::state::DockState;
use crate::model::tree::{Axis, Node, NodeId};

/// Height of a tab bar in CSS pixels. `dock.css` sets the same height.
pub const STRIP: f64 = 30.0;

/// A length along one axis of the dock: `frac` of its size plus `px` CSS pixels.
#[derive(Copy, Clone, PartialEq, Debug, Default)]
pub struct Lin {
    pub frac: f64,
    pub px: f64,
}

impl Lin {
    pub const ZERO: Self = Self { frac: 0.0, px: 0.0 };
    pub const FULL: Self = Self { frac: 1.0, px: 0.0 };

    pub const fn px(px: f64) -> Self {
        Self { frac: 0.0, px }
    }

    /// Returns the length in pixels on a dock `size` pixels along this axis.
    pub fn resolve(self, size: f64) -> f64 {
        self.frac * size + self.px
    }
}

impl Add for Lin {
    type Output = Self;
    fn add(self, other: Self) -> Self {
        Self {
            frac: self.frac + other.frac,
            px: self.px + other.px,
        }
    }
}

impl Sub for Lin {
    type Output = Self;
    fn sub(self, other: Self) -> Self {
        Self {
            frac: self.frac - other.frac,
            px: self.px - other.px,
        }
    }
}

impl Mul<f64> for Lin {
    type Output = Self;
    fn mul(self, by: f64) -> Self {
        Self {
            frac: self.frac * by,
            px: self.px * by,
        }
    }
}

/// A rectangle of the dock: `x` and `w` along its width, `y` and `h` along its height.
#[derive(Copy, Clone, PartialEq, Debug, Default)]
pub struct Rect {
    pub x: Lin,
    pub y: Lin,
    pub w: Lin,
    pub h: Lin,
}

impl Rect {
    pub const FULL: Self = Self {
        x: Lin::ZERO,
        y: Lin::ZERO,
        w: Lin::FULL,
        h: Lin::FULL,
    };

    /// Returns the rectangle without its top `px` pixels.
    pub fn below(self, px: f64) -> Self {
        Self {
            y: self.y + Lin::px(px),
            h: self.h - Lin::px(px),
            ..self
        }
    }

    /// Returns the rectangle as `left`, `top`, `width` and `height` style values on a dock `size`
    /// large.
    pub fn css(self, size: (f64, f64)) -> [String; 4] {
        let [x, y, w, h] = self.resolve(size);
        [x, y, w.max(0.0), h.max(0.0)].map(|v| format!("{v:.2}px"))
    }

    /// Returns the rectangle in pixels for a dock of size `size`, as x, y, width and height.
    pub fn resolve(self, size: (f64, f64)) -> [f64; 4] {
        [
            self.x.resolve(size.0),
            self.y.resolve(size.1),
            self.w.resolve(size.0),
            self.h.resolve(size.1),
        ]
    }
}

/// A group with the rectangle it is drawn in.
#[derive(Clone, PartialEq, Debug)]
pub struct Placed {
    pub id: NodeId,
    pub region: Region,
    pub tabs: Vec<PanelId>,
    pub active: PanelId,
    pub rect: Rect,
    /// True when the group is in a collapsed side dock. It is then out of sight, except at the
    /// bottom, where its tab bar still shows.
    pub collapsed: bool,
}

/// The thing a divider resizes: two neighbouring children of a split, or a side dock.
#[derive(Copy, Clone, PartialEq, Eq, Hash, Debug)]
pub enum DividerKey {
    /// Child `index` of split `split` and the next one.
    Split(NodeId, usize),
    Side(Side),
}

/// A boundary that can be dragged.
#[derive(Copy, Clone, PartialEq, Debug)]
pub struct Divider {
    pub key: DividerKey,
    /// `Row` for a vertical line between things side by side.
    pub axis: Axis,
    /// The line itself: no width (`Row`) or no height (`Column`).
    pub line: Rect,
    /// Rectangle of the split itself. For a side dock, this is the dock's rectangle.
    pub area: Rect,
}

/// Everything the dock draws, in drawing order.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Arranged {
    pub groups: Vec<Placed>,
    pub dividers: Vec<Divider>,
    /// The center's rectangle, which an empty center fills with its placeholder.
    pub center: Rect,
}

impl Arranged {
    pub fn group(&self, id: NodeId) -> Option<&Placed> {
        self.groups.iter().find(|g| g.id == id)
    }

    /// Returns the group `panel` is a tab of, if any.
    pub fn group_of(&self, panel: PanelId) -> Option<&Placed> {
        self.groups.iter().find(|g| g.tabs.contains(&panel))
    }

    pub fn divider(&self, key: DividerKey) -> Option<&Divider> {
        self.dividers.iter().find(|d| d.key == key)
    }
}

/// Returns how far a side dock reaches into the dock, as the center sees it.
///
/// An open dock reaches its size. A collapsed bottom dock keeps its tab bar, and a gone or
/// collapsed side reaches nothing.
fn reach(state: &DockState, side: Side) -> f64 {
    let dock = state.side(side);
    match (&dock.root, dock.open, side) {
        (None, _, _) => 0.0,
        (Some(_), true, _) => f64::from(dock.size),
        (Some(_), false, Side::Bottom) => STRIP,
        (Some(_), false, _) => 0.0,
    }
}

/// Returns where a side dock is, open or collapsed.
pub fn side_rect(state: &DockState, side: Side) -> Rect {
    let size = f64::from(state.side(side).size);
    let open = state.side(side).open;
    let (left, right) = (reach(state, Side::Left), reach(state, Side::Right));
    match side {
        Side::Left => Rect {
            x: Lin::px(if open { 0.0 } else { -size }),
            y: Lin::ZERO,
            w: Lin::px(size),
            h: Lin::FULL,
        },
        Side::Right => Rect {
            x: Lin::FULL - Lin::px(if open { size } else { 0.0 }),
            y: Lin::ZERO,
            w: Lin::px(size),
            h: Lin::FULL,
        },
        Side::Bottom => Rect {
            x: Lin::px(left),
            y: Lin::FULL - Lin::px(reach(state, Side::Bottom)),
            w: Lin::FULL - Lin::px(left + right),
            h: Lin::px(size),
        },
    }
}

/// Returns where a side dock would be once a drop opens it, at its size.
pub fn side_preview(state: &DockState, side: Side) -> Rect {
    let size = f64::from(state.side(side).size);
    let (left, right) = (reach(state, Side::Left), reach(state, Side::Right));
    match side {
        Side::Left => Rect {
            w: Lin::px(size),
            ..Rect::FULL
        },
        Side::Right => Rect {
            x: Lin::FULL - Lin::px(size),
            w: Lin::px(size),
            ..Rect::FULL
        },
        Side::Bottom => Rect {
            x: Lin::px(left),
            y: Lin::FULL - Lin::px(size),
            w: Lin::FULL - Lin::px(left + right),
            h: Lin::px(size),
        },
    }
}

/// Returns the center's rectangle, which is what the side docks leave.
pub fn center_rect(state: &DockState) -> Rect {
    let (left, right) = (reach(state, Side::Left), reach(state, Side::Right));
    Rect {
        x: Lin::px(left),
        y: Lin::ZERO,
        w: Lin::FULL - Lin::px(left + right),
        h: Lin::FULL - Lin::px(reach(state, Side::Bottom)),
    }
}

pub fn arrange(state: &DockState) -> Arranged {
    let mut out = Arranged {
        center: center_rect(state),
        ..Arranged::default()
    };
    if let Some(root) = &state.center {
        walk(root, Region::Center, out.center, false, &mut out);
    }
    for side in Side::ALL {
        let dock = state.side(side);
        let Some(root) = &dock.root else { continue };
        let area = side_rect(state, side);
        walk(root, Region::Side(side), area, !dock.open, &mut out);
        if dock.open {
            let line = match side {
                Side::Left => Rect {
                    x: area.x + area.w,
                    w: Lin::ZERO,
                    ..area
                },
                Side::Right => Rect {
                    w: Lin::ZERO,
                    ..area
                },
                Side::Bottom => Rect {
                    h: Lin::ZERO,
                    ..area
                },
            };
            out.dividers.push(Divider {
                key: DividerKey::Side(side),
                axis: side.axis(),
                line,
                area,
            });
        }
    }
    out
}

fn walk(node: &Node, region: Region, area: Rect, collapsed: bool, out: &mut Arranged) {
    match node {
        Node::Group(group) => out.groups.push(Placed {
            id: group.id,
            region,
            tabs: group.tabs.clone(),
            active: group.active,
            rect: area,
            collapsed,
        }),
        Node::Split {
            id,
            axis,
            children,
            sizes,
        } => {
            let mut at = 0.0;
            for (index, (child, share)) in children.iter().zip(sizes).enumerate() {
                let part = match axis {
                    Axis::Row => Rect {
                        x: area.x + area.w * at,
                        w: area.w * *share,
                        ..area
                    },
                    Axis::Column => Rect {
                        y: area.y + area.h * at,
                        h: area.h * *share,
                        ..area
                    },
                };
                walk(child, region, part, collapsed, out);
                at += share;
                if index + 1 < children.len() && !collapsed {
                    let line = match axis {
                        Axis::Row => Rect {
                            x: area.x + area.w * at,
                            w: Lin::ZERO,
                            ..area
                        },
                        Axis::Column => Rect {
                            y: area.y + area.h * at,
                            h: Lin::ZERO,
                            ..area
                        },
                    };
                    out.dividers.push(Divider {
                        key: DividerKey::Split(*id, index),
                        axis: *axis,
                        line,
                        area,
                    });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::place::{Edge, Place};

    const SIZE: (f64, f64) = (1200.0, 800.0);

    fn layout() -> DockState {
        DockState::new()
            .with(1, Place::Center)
            .with(2, Place::Side(Side::Left))
            .with(3, Place::Side(Side::Right))
            .with(4, Place::Side(Side::Bottom))
            .with_side_size(Side::Left, 200.0)
            .with_side_size(Side::Right, 300.0)
            .with_side_size(Side::Bottom, 150.0)
    }

    fn rect_of(arranged: &Arranged, panel: PanelId) -> [f64; 4] {
        arranged.group_of(panel).unwrap().rect.resolve(SIZE)
    }

    #[test]
    fn side_docks_frame_the_center() {
        let a = arrange(&layout());
        assert_eq!(rect_of(&a, 2), [0.0, 0.0, 200.0, 800.0]);
        assert_eq!(rect_of(&a, 3), [900.0, 0.0, 300.0, 800.0]);
        assert_eq!(rect_of(&a, 4), [200.0, 650.0, 700.0, 150.0]);
        assert_eq!(rect_of(&a, 1), [200.0, 0.0, 700.0, 650.0]);
        assert_eq!(a.dividers.len(), 3);
    }

    #[test]
    fn collapsed_sides_slide_out_and_the_bottom_keeps_its_tab_bar() {
        let state = layout()
            .with_side_open(Side::Left, false)
            .with_side_open(Side::Bottom, false);
        let a = arrange(&state);
        assert_eq!(rect_of(&a, 2), [-200.0, 0.0, 200.0, 800.0]);
        assert_eq!(rect_of(&a, 1), [0.0, 0.0, 900.0, 800.0 - STRIP]);
        assert_eq!(rect_of(&a, 4)[1], 800.0 - STRIP);
        assert!(a.group_of(2).unwrap().collapsed);
        assert_eq!(a.dividers.len(), 1, "only the right dock's divider");
    }

    #[test]
    fn splits_share_their_room() {
        let state = layout().with(5, Place::Split(1, Edge::Right));
        let a = arrange(&state);
        assert_eq!(rect_of(&a, 1), [200.0, 0.0, 350.0, 650.0]);
        assert_eq!(rect_of(&a, 5), [550.0, 0.0, 350.0, 650.0]);
        let split = a
            .dividers
            .iter()
            .find(|d| matches!(d.key, DividerKey::Split(..)))
            .unwrap();
        assert_eq!(split.line.resolve(SIZE)[0], 550.0);
    }

    #[test]
    fn rectangles_style_in_pixels() {
        let rect = Rect {
            x: Lin::FULL * 0.5 + Lin::px(2.0),
            ..Rect::FULL
        }
        .below(STRIP);
        assert_eq!(
            rect.css((1000.0, 600.0)),
            ["502.00px", "30.00px", "1000.00px", "570.00px"]
        );
    }
}
