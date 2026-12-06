//! Opens, collapses and resizes the side docks, both on request and automatically as the window
//! gets narrower.

use zgui::prelude::*;

use crate::dock::Dock;
use crate::model::geometry::STRIP;
use crate::model::place::Side;
use crate::model::tree::NodeId;

/// Smallest width in CSS pixels that a side dock can be dragged to.
pub(crate) const MIN_SIDE: f32 = 120.0;
/// Smallest width in CSS pixels that the center keeps when a side dock's edge is dragged.
pub(crate) const MIN_CENTER: f32 = 160.0;

impl Dock {
    /// Opens a collapsed side dock or collapses an open one, as the user chose.
    ///
    /// A later window resize does not undo it.
    pub fn toggle_side(self, side: Side) {
        let open = self.state.with_untracked(|s| s.side(side).open);
        self.adapt.update_value(|a| a.forget(side));
        self.set_side_open(side, !open);
    }

    /// Returns true if the side dock exists and is open.
    pub fn side_open(self, side: Side) -> bool {
        self.state
            .with(|s| s.side(side).root.is_some() && s.side(side).open)
    }

    /// Returns true if the side dock has panels, whether it is open or collapsed.
    pub fn has_side(self, side: Side) -> bool {
        self.state.with(|s| s.side(side).root.is_some())
    }

    /// Opens or collapses a side dock. A dock without panels keeps the choice for when it has
    /// some.
    pub fn set_side_open(self, side: Side, open: bool) {
        if self.state.with_untracked(|s| s.side(side).open) != open {
            self.state.update(|s| s.side_mut(side).open = open);
        }
        if open {
            self.adapt.update_value(|a| a.forget(side));
        }
    }

    /// Returns the size of the side dock in CSS pixels, measured across the window toward the
    /// center.
    ///
    /// The size is kept while the dock is collapsed.
    pub fn side_size(self, side: Side) -> f32 {
        self.state.with(|s| s.side(side).size)
    }

    /// Sets a side dock's size in CSS pixels along its axis.
    pub fn set_side_size(self, side: Side, size: f32) {
        let size = size.max(0.0);
        if self.state.with_untracked(|s| s.side(side).size) != size {
            self.state.update(|s| s.side_mut(side).size = size);
        }
    }

    /// Collapses or opens the side docks as the window width changes.
    ///
    /// The right dock collapses below 1040 px of window width and the left below 720 px. They open
    /// again as the window widens, unless the user toggled them meanwhile. The
    /// [`DockArea`](crate::DockArea) calls it as its window resizes, unless told not to.
    pub fn adapt(self, width: f32) {
        let open = |side: Side| self.state.with_untracked(|s| s.side(side).open);
        let changes = self
            .adapt
            .try_update_value(|a| a.step(width, open))
            .unwrap_or_default();
        for (side, open) in changes {
            if self.state.with_untracked(|s| s.side(side).open) != open {
                self.state.update(|s| s.side_mut(side).open = open);
            }
        }
    }

    /// Returns the largest size a side dock may take on a dock `field` pixels large.
    ///
    /// That is the room the center and the other side docks leave.
    pub(crate) fn max_side(self, side: Side, field: (f32, f32)) -> f32 {
        let reach = |other: Side| {
            self.state.with_untracked(|s| {
                let dock = s.side(other);
                match (dock.root.is_some(), dock.open) {
                    (true, true) => dock.size,
                    (true, false) if other == Side::Bottom => STRIP as f32,
                    _ => 0.0,
                }
            })
        };
        let room = match side {
            Side::Left => field.0 - reach(Side::Right),
            Side::Right => field.0 - reach(Side::Left),
            Side::Bottom => field.1,
        };
        (room - MIN_CENTER).max(MIN_SIDE)
    }

    /// Returns the shares of the children of split `id` and the smallest size each child can take.
    ///
    /// The smallest sizes are in CSS pixels along the split.
    pub(crate) fn shares(self, id: NodeId) -> Option<(Vec<f64>, Vec<f64>)> {
        use crate::model::tree::Node;
        self.state.with_untracked(|s| match s.split(id)? {
            Node::Split {
                axis,
                children,
                sizes,
                ..
            } => Some((
                sizes.clone(),
                children.iter().map(|c| c.min_along(*axis)).collect(),
            )),
            Node::Group(_) => None,
        })
    }

    /// Gives the children of split `id` new shares.
    pub(crate) fn resize(self, id: NodeId, sizes: Vec<f64>) {
        self.state.update(|s| {
            if let Some(held) = s.sizes_mut(id) {
                *held = sizes;
            }
        });
    }
}
