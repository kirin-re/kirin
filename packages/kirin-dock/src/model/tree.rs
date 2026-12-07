//! Split trees, which are rows and columns of splits with tab groups as leaves.
//!
//! `ops.rs` holds the operations that docking performs on them.

use serde::{Deserialize, Serialize};

use crate::PanelId;

/// Name of a split or a group within one dock.
///
/// Groups keep their names while panels move, so a group's frame stays mounted and glides to its
/// new place.
pub type NodeId = u32;

/// Which way a split lays out its children: side by side, or one above the other.
#[derive(Copy, Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Axis {
    Row,
    Column,
}

/// Where on a group a dragged panel lands: in its tabs, or in a new group beside it.
#[derive(Copy, Clone, PartialEq, Eq, Hash, Debug)]
pub enum Zone {
    Center,
    Left,
    Right,
    Top,
    Bottom,
}

impl Zone {
    /// Returns the axis of the split a drop on this side makes, or `None` for the center.
    pub const fn axis(self) -> Option<Axis> {
        match self {
            Self::Left | Self::Right => Some(Axis::Row),
            Self::Top | Self::Bottom => Some(Axis::Column),
            Self::Center => None,
        }
    }

    /// Returns true if the new group goes before the group it was dropped on.
    pub const fn before(self) -> bool {
        matches!(self, Self::Left | Self::Top)
    }
}

/// A group of tabbed panels, one of them showing.
///
/// A group is never empty: the last panel to leave takes it along, see `ops::prune`.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Group {
    pub id: NodeId,
    pub tabs: Vec<PanelId>,
    pub active: PanelId,
}

impl Group {
    /// Creates a group holding one panel.
    pub fn new(id: NodeId, panel: PanelId) -> Self {
        Self {
            id,
            tabs: vec![panel],
            active: panel,
        }
    }

    /// Adds `panel` at `index` (the end when `None`) and shows it. A panel already here moves.
    pub fn insert(&mut self, panel: PanelId, index: Option<usize>) {
        self.tabs.retain(|p| *p != panel);
        let at = index.unwrap_or(self.tabs.len()).min(self.tabs.len());
        self.tabs.insert(at, panel);
        self.active = panel;
    }

    /// Keeps the tabs `keep` accepts. When the showing one goes, its neighbour shows instead.
    pub fn retain(&mut self, keep: &impl Fn(PanelId) -> bool) {
        let at = self.tabs.iter().position(|p| *p == self.active);
        self.tabs.retain(|p| keep(*p));
        if !self.tabs.contains(&self.active)
            && let Some(at) = at
            && !self.tabs.is_empty()
        {
            self.active = self.tabs[at.min(self.tabs.len() - 1)];
        }
    }
}

/// A split of children with their lengths, or a group.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Node {
    Split {
        id: NodeId,
        axis: Axis,
        children: Vec<Node>,
        /// One length in CSS pixels per child, along the split.
        ///
        /// The lengths add up to the split's own length once the layout is fitted to the dock's
        /// size. A change in that size goes to the longest child (see [`fit`]), so resizing the
        /// window resizes the largest part of each split and keeps the others as they are.
        sizes: Vec<f64>,
    },
    Group(Group),
}

/// Returns `sizes` changed to add up to `total`, with each child kept at its minimum in `mins`.
///
/// The longest child takes the whole difference when growing. When shrinking, the longest child
/// gives up room down to its minimum first, then the next longest, and so on. If every child is at
/// its minimum, the result is longer than `total`.
pub fn fit(sizes: &[f64], mins: &[f64], total: f64) -> Vec<f64> {
    let mut out = sizes.to_vec();
    let delta = total - sizes.iter().sum::<f64>();
    let mut order: Vec<usize> = (0..sizes.len()).collect();
    // A stable sort keeps the first of equally long children ahead.
    order.sort_by(|a, b| sizes[*b].total_cmp(&sizes[*a]));
    if delta >= 0.0 {
        if let Some(longest) = order.first() {
            out[*longest] += delta;
        }
        return out;
    }
    let mut owed = -delta;
    for index in order {
        let given = (out[index] - mins[index]).max(0.0).min(owed);
        out[index] -= given;
        owed -= given;
    }
    out
}

/// Smallest size in CSS pixels that a group can take, both across a split and along it.
pub const MIN_WIDE: f64 = 120.0;
pub const MIN_TALL: f64 = 72.0;

impl Node {
    pub fn id(&self) -> NodeId {
        match self {
            Self::Group(group) => group.id,
            Self::Split { id, .. } => *id,
        }
    }

    pub fn group_mut(&mut self, id: NodeId) -> Option<&mut Group> {
        match self {
            Self::Group(group) => (group.id == id).then_some(group),
            Self::Split { children, .. } => children.iter_mut().find_map(|c| c.group_mut(id)),
        }
    }

    /// Adds every group to `out`, in reading order.
    pub fn groups<'a>(&'a self, out: &mut Vec<&'a Group>) {
        match self {
            Self::Group(group) => out.push(group),
            Self::Split { children, .. } => children.iter().for_each(|c| c.groups(out)),
        }
    }

    /// Returns the first group in reading order.
    pub fn first_group(&self) -> &Group {
        match self {
            Self::Group(group) => group,
            Self::Split { children, .. } => children[0].first_group(),
        }
    }

    /// Returns the largest id in this node.
    pub fn max_id(&self) -> NodeId {
        match self {
            Self::Group(group) => group.id,
            Self::Split { id, children, .. } => {
                children.iter().map(Self::max_id).fold(*id, NodeId::max)
            }
        }
    }

    /// Returns the smallest size in CSS pixels that this node can take along `axis`.
    ///
    /// A split along `axis` needs the minimums of all its children together. A split across `axis`
    /// needs the largest minimum of its children.
    pub fn min_along(&self, axis: Axis) -> f64 {
        match self {
            Self::Group(_) if axis == Axis::Row => MIN_WIDE,
            Self::Group(_) => MIN_TALL,
            Self::Split {
                axis: own,
                children,
                ..
            } => {
                let mins = children.iter().map(|c| c.min_along(axis));
                if *own == axis {
                    mins.sum()
                } else {
                    mins.fold(0.0, f64::max)
                }
            }
        }
    }

    /// Returns the split called `id`.
    pub fn split(&self, id: NodeId) -> Option<&Self> {
        match self {
            Self::Group(_) => None,
            Self::Split { id: own, .. } if *own == id => Some(self),
            Self::Split { children, .. } => children.iter().find_map(|c| c.split(id)),
        }
    }

    /// Returns the split called `id`, for editing.
    pub fn split_mut(&mut self, id: NodeId) -> Option<&mut Self> {
        match self {
            Self::Group(_) => None,
            Self::Split { id: own, .. } if *own == id => Some(self),
            Self::Split { children, .. } => children.iter_mut().find_map(|c| c.split_mut(id)),
        }
    }

    /// Fits the lengths of every split inside this node to a node `size` pixels large.
    pub fn fit(&mut self, size: (f64, f64)) {
        let Self::Split {
            axis,
            children,
            sizes,
            ..
        } = self
        else {
            return;
        };
        let mins: Vec<f64> = children.iter().map(|c| c.min_along(*axis)).collect();
        let total = match axis {
            Axis::Row => size.0,
            Axis::Column => size.1,
        };
        *sizes = fit(sizes, &mins, total);
        for (child, length) in children.iter_mut().zip(sizes.iter()) {
            child.fit(match axis {
                Axis::Row => (*length, size.1),
                Axis::Column => (size.0, *length),
            });
        }
    }

    /// Returns the split that has `id` as a direct child, with the child's index in it.
    pub fn parent_of(&mut self, id: NodeId) -> Option<(&mut Self, usize)> {
        let Self::Split { children, .. } = &*self else {
            return None;
        };
        if let Some(index) = children.iter().position(|c| c.id() == id) {
            return Some((self, index));
        }
        match self {
            Self::Split { children, .. } => children.iter_mut().find_map(|c| c.parent_of(id)),
            Self::Group(_) => None,
        }
    }

    /// Checks that a loaded tree is well formed.
    ///
    /// Groups must have tabs with one showing, and splits must have two or more children, each with
    /// a length. No panel or id may appear twice. `panels` and `ids` collect what was seen across
    /// trees.
    ///
    /// # Errors
    ///
    /// Returns the first problem found.
    pub fn validate(&self, panels: &mut Vec<PanelId>, ids: &mut Vec<NodeId>) -> Result<(), String> {
        if ids.contains(&self.id()) {
            return Err(format!("node {} appears twice", self.id()));
        }
        ids.push(self.id());
        match self {
            Self::Group(group) => {
                if group.tabs.is_empty() {
                    return Err(format!("group {} has no tabs", group.id));
                }
                if !group.tabs.contains(&group.active) {
                    return Err(format!("group {} shows a panel it does not hold", group.id));
                }
                for panel in &group.tabs {
                    if panels.contains(panel) {
                        return Err(format!("panel {panel} appears twice"));
                    }
                    panels.push(*panel);
                }
                Ok(())
            }
            Self::Split {
                id,
                children,
                sizes,
                ..
            } => {
                if children.len() < 2 || sizes.len() != children.len() {
                    return Err(format!("split {id} is malformed"));
                }
                if sizes.iter().any(|s| !s.is_finite() || *s <= 0.0) {
                    return Err(format!("split {id} has an invalid length"));
                }
                children.iter().try_for_each(|c| c.validate(panels, ids))
            }
        }
    }
}
