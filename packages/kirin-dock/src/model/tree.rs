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

/// A split of children with their shares of it, or a group.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Node {
    Split {
        id: NodeId,
        axis: Axis,
        children: Vec<Node>,
        /// One share per child, adding up to one.
        sizes: Vec<f64>,
    },
    Group(Group),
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

    /// Returns true if this node or one inside it is called `id`.
    pub fn contains(&self, id: NodeId) -> bool {
        self.id() == id
            || matches!(self, Self::Split { children, .. } if children.iter().any(|c| c.contains(id)))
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
    /// A split along `axis` can shrink until its children reach their minimums at their current
    /// shares. A split across `axis` can shrink until its largest child reaches its minimum.
    pub fn min_along(&self, axis: Axis) -> f64 {
        match self {
            Self::Group(_) if axis == Axis::Row => MIN_WIDE,
            Self::Group(_) => MIN_TALL,
            Self::Split {
                axis: own,
                children,
                sizes,
                ..
            } => children
                .iter()
                .zip(sizes)
                .map(|(c, share)| {
                    let min = c.min_along(axis);
                    if *own == axis {
                        min / share.max(0.01)
                    } else {
                        min
                    }
                })
                .fold(0.0, f64::max),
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

    /// Returns the shares of the split called `id`, for editing.
    pub fn sizes_mut(&mut self, id: NodeId) -> Option<&mut Vec<f64>> {
        match self {
            Self::Group(_) => None,
            Self::Split {
                id: own,
                sizes,
                children,
                ..
            } => {
                if *own == id {
                    Some(sizes)
                } else {
                    children.iter_mut().find_map(|c| c.sizes_mut(id))
                }
            }
        }
    }

    /// Checks that a loaded tree is well formed.
    ///
    /// Groups must have tabs with one showing, and splits must have two or more children, each with
    /// a share. No panel or id may appear twice. `panels` and `ids` collect what was seen across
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
                    return Err(format!("split {id} has an invalid share"));
                }
                children.iter().try_for_each(|c| c.validate(panels, ids))
            }
        }
    }
}
