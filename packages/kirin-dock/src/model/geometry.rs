//! Turns the layout into rectangles in CSS pixels, for a dock of a given size.
//!
//! The layout's split lengths are first fitted to the size, so a resized window shows the largest
//! part of each split growing or shrinking while the others keep their lengths.

use crate::PanelId;
use crate::model::place::Edge;
use crate::model::state::DockState;
use crate::model::tree::{Axis, Node, NodeId, fit};

/// Height of a tab bar in CSS pixels. `dock.css` sets the same height.
pub const STRIP: f64 = 30.0;
/// Share of the dock's length that a panel dropped along one of its edges takes.
pub const EDGE_SHARE: f64 = 0.25;

/// A rectangle of the dock in CSS pixels.
#[derive(Copy, Clone, PartialEq, Debug, Default)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    /// Returns the rectangle without its top `px` pixels.
    pub fn below(self, px: f64) -> Self {
        Self {
            y: self.y + px,
            h: self.h - px,
            ..self
        }
    }

    /// Returns the rectangle as `left`, `top`, `width` and `height` style values.
    pub fn css(self) -> [String; 4] {
        [self.x, self.y, self.w.max(0.0), self.h.max(0.0)].map(|v| format!("{v:.2}px"))
    }
}

/// A group with the rectangle it is drawn in.
#[derive(Clone, PartialEq, Debug)]
pub struct Placed {
    pub id: NodeId,
    pub tabs: Vec<PanelId>,
    pub active: PanelId,
    pub rect: Rect,
}

/// The boundary after child `index` of split `split`, which trades room between that child and
/// the next.
#[derive(Copy, Clone, PartialEq, Eq, Hash, Debug)]
pub struct DividerKey {
    pub split: NodeId,
    pub index: usize,
}

/// A boundary that can be dragged.
#[derive(Copy, Clone, PartialEq, Debug)]
pub struct Divider {
    pub key: DividerKey,
    /// `Row` for a vertical line between things side by side.
    pub axis: Axis,
    /// The line itself: no width (`Row`) or no height (`Column`).
    pub line: Rect,
}

/// Everything the dock draws, in drawing order.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Arranged {
    pub groups: Vec<Placed>,
    pub dividers: Vec<Divider>,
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

/// Returns where a group dropped along `edge` of a dock `size` large would be.
pub fn edge_rect(size: (f64, f64), edge: Edge) -> Rect {
    let (w, h) = (size.0 * EDGE_SHARE, size.1 * EDGE_SHARE);
    match edge {
        Edge::Left => Rect {
            x: 0.0,
            y: 0.0,
            w,
            h: size.1,
        },
        Edge::Right => Rect {
            x: size.0 - w,
            y: 0.0,
            w,
            h: size.1,
        },
        Edge::Top => Rect {
            x: 0.0,
            y: 0.0,
            w: size.0,
            h,
        },
        Edge::Bottom => Rect {
            x: 0.0,
            y: size.1 - h,
            w: size.0,
            h,
        },
    }
}

/// Returns the groups and dividers of `state` on a dock `size` large.
pub fn arrange(state: &DockState, size: (f64, f64)) -> Arranged {
    let mut out = Arranged::default();
    if let Some(root) = &state.root {
        let area = Rect {
            x: 0.0,
            y: 0.0,
            w: size.0,
            h: size.1,
        };
        walk(root, area, &mut out);
    }
    out
}

fn walk(node: &Node, area: Rect, out: &mut Arranged) {
    let (id, axis, children, sizes) = match node {
        Node::Group(group) => {
            out.groups.push(Placed {
                id: group.id,
                tabs: group.tabs.clone(),
                active: group.active,
                rect: area,
            });
            return;
        }
        Node::Split {
            id,
            axis,
            children,
            sizes,
        } => (id, axis, children, sizes),
    };
    let mins: Vec<f64> = children.iter().map(|c| c.min_along(*axis)).collect();
    let total = match axis {
        Axis::Row => area.w,
        Axis::Column => area.h,
    };
    let lengths = fit(sizes, &mins, total);
    let mut at = 0.0;
    for (index, (child, length)) in children.iter().zip(&lengths).enumerate() {
        let part = match axis {
            Axis::Row => Rect {
                x: area.x + at,
                w: *length,
                ..area
            },
            Axis::Column => Rect {
                y: area.y + at,
                h: *length,
                ..area
            },
        };
        walk(child, part, out);
        at += length;
        if index + 1 < children.len() {
            let line = match axis {
                Axis::Row => Rect {
                    x: area.x + at,
                    w: 0.0,
                    ..area
                },
                Axis::Column => Rect {
                    y: area.y + at,
                    h: 0.0,
                    ..area
                },
            };
            out.dividers.push(Divider {
                key: DividerKey { split: *id, index },
                axis: *axis,
                line,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::place::Place;

    fn layout() -> DockState {
        DockState::new()
            .with(1, Place::Focused)
            .with(2, Place::Split(1, Edge::Left))
            .with(3, Place::Split(1, Edge::Right))
            .with(4, Place::Split(1, Edge::Bottom))
            .with_length(2, 200.0)
            .with_length(3, 300.0)
    }

    fn rect_of(arranged: &Arranged, panel: PanelId) -> [f64; 4] {
        let r = arranged.group_of(panel).unwrap().rect;
        [r.x, r.y, r.w, r.h]
    }

    #[test]
    fn splits_tile_the_dock() {
        let a = arrange(&layout(), (1200.0, 800.0));
        assert_eq!(rect_of(&a, 2), [0.0, 0.0, 200.0, 800.0]);
        assert_eq!(rect_of(&a, 1), [200.0, 0.0, 700.0, 400.0]);
        assert_eq!(rect_of(&a, 4), [200.0, 400.0, 700.0, 400.0]);
        assert_eq!(rect_of(&a, 3), [900.0, 0.0, 300.0, 800.0]);
        assert_eq!(a.dividers.len(), 3);
    }

    #[test]
    fn a_small_dock_keeps_every_group_at_its_minimum() {
        let a = arrange(&layout(), (300.0, 800.0));
        let widths: Vec<f64> = [2, 1, 3].map(|p| rect_of(&a, p)[2]).to_vec();
        assert_eq!(widths, [120.0, 120.0, 120.0]);
    }

    #[test]
    fn rectangles_style_in_pixels() {
        let rect = Rect {
            x: 502.0,
            y: 0.0,
            w: 1000.0,
            h: 600.0,
        }
        .below(STRIP);
        assert_eq!(rect.css(), ["502.00px", "30.00px", "1000.00px", "570.00px"]);
    }
}
