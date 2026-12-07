//! The parts of the dock that a dragged tab can aim at, measured in pixels.
//!
//! These are the zones of a group, the slots between tabs, and the bands along the dock's edges
//! that put a panel along that whole edge.

use crate::model::place::Edge;
use crate::model::tree::Zone;

/// The share of a group, from each edge, that splits it rather than joining its tabs.
const EDGE_SHARE: f32 = 0.25;
/// Distance in pixels from the dock's edge within which a drop goes along that edge.
pub const EDGE_BAND: f32 = 28.0;

/// A rectangle in CSS pixels.
#[derive(Copy, Clone, PartialEq, Debug, Default)]
pub struct Px {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Px {
    pub fn contains(self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }

    /// Returns the rectangle grown by `by` on every side.
    pub fn grow(self, by: f32) -> Self {
        Self {
            x: self.x - by,
            y: self.y - by,
            w: self.w + 2.0 * by,
            h: self.h + 2.0 * by,
        }
    }

    /// Returns the rectangle moved so that `origin` becomes its corner's zero point.
    pub fn relative_to(self, origin: (f32, f32)) -> Self {
        Self {
            x: self.x - origin.0,
            y: self.y - origin.1,
            ..self
        }
    }

    /// Returns the part of this rectangle that a drop on `zone` fills.
    ///
    /// That is a half, or the whole rectangle for the center.
    pub fn part(self, zone: Zone) -> Self {
        let (hw, hh) = (self.w / 2.0, self.h / 2.0);
        match zone {
            Zone::Center => self,
            Zone::Left => Self { w: hw, ..self },
            Zone::Right => Self {
                x: self.x + hw,
                w: hw,
                ..self
            },
            Zone::Top => Self { h: hh, ..self },
            Zone::Bottom => Self {
                y: self.y + hh,
                h: hh,
                ..self
            },
        }
    }
}

/// Returns the zone of a group's content that the point `(x, y)` falls in.
///
/// Within a quarter of the group's size from an edge, the zone is that edge. Elsewhere it is the
/// center.
pub fn zone_at(body: Px, x: f32, y: f32) -> Zone {
    let fx = (x - body.x) / body.w.max(1.0);
    let fy = (y - body.y) / body.h.max(1.0);
    let edges = [
        (fx, Zone::Left),
        (1.0 - fx, Zone::Right),
        (fy, Zone::Top),
        (1.0 - fy, Zone::Bottom),
    ];
    edges
        .into_iter()
        .filter(|(d, _)| *d < EDGE_SHARE)
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map_or(Zone::Center, |(_, zone)| zone)
}

/// Returns the slot where a tab dropped at `x` goes among the tabs.
///
/// `tabs` holds the left edge and width of each tab, in order. The slot is before the first tab
/// whose middle lies past `x`.
pub fn slot_at(tabs: &[(f32, f32)], x: f32) -> usize {
    tabs.iter()
        .position(|(left, width)| x < left + width / 2.0)
        .unwrap_or(tabs.len())
}

/// Returns the edge of the dock `field` whose band holds the point, if any.
///
/// The top edge has no band, since the tab bars run along it.
pub fn edge_at(field: Px, x: f32, y: f32) -> Option<Edge> {
    if !field.contains(x, y) {
        return None;
    }
    if x < field.x + EDGE_BAND {
        Some(Edge::Left)
    } else if x >= field.x + field.w - EDGE_BAND {
        Some(Edge::Right)
    } else if y >= field.y + field.h - EDGE_BAND {
        Some(Edge::Bottom)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BODY: Px = Px {
        x: 100.0,
        y: 100.0,
        w: 400.0,
        h: 200.0,
    };

    #[test]
    fn zones_are_the_nearest_edge_or_the_centre() {
        assert_eq!(zone_at(BODY, 300.0, 200.0), Zone::Center);
        assert_eq!(zone_at(BODY, 110.0, 200.0), Zone::Left);
        assert_eq!(zone_at(BODY, 490.0, 200.0), Zone::Right);
        assert_eq!(zone_at(BODY, 300.0, 105.0), Zone::Top);
        assert_eq!(zone_at(BODY, 300.0, 295.0), Zone::Bottom);
        // In a corner, the nearer edge wins.
        assert_eq!(zone_at(BODY, 105.0, 140.0), Zone::Left);
    }

    #[test]
    fn slots_fall_between_tab_middles() {
        let tabs = [(0.0, 100.0), (100.0, 60.0), (160.0, 80.0)];
        assert_eq!(slot_at(&tabs, 10.0), 0);
        assert_eq!(slot_at(&tabs, 60.0), 1);
        assert_eq!(slot_at(&tabs, 140.0), 2);
        assert_eq!(slot_at(&tabs, 500.0), 3);
        assert_eq!(slot_at(&[], 5.0), 0);
    }

    #[test]
    fn edge_bands_name_their_side() {
        let field = Px {
            x: 0.0,
            y: 0.0,
            w: 1000.0,
            h: 600.0,
        };
        assert_eq!(edge_at(field, 5.0, 300.0), Some(Edge::Left));
        assert_eq!(edge_at(field, 995.0, 300.0), Some(Edge::Right));
        assert_eq!(edge_at(field, 500.0, 590.0), Some(Edge::Bottom));
        assert_eq!(edge_at(field, 500.0, 5.0), None);
        assert_eq!(edge_at(field, -5.0, 300.0), None);
    }

    #[test]
    fn parts_halve_the_rectangle() {
        assert_eq!(BODY.part(Zone::Right).x, 300.0);
        assert_eq!(BODY.part(Zone::Bottom).h, 100.0);
        assert_eq!(BODY.part(Zone::Center), BODY);
    }
}
