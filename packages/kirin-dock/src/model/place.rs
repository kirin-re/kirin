//! The places where the dock's API can put panels: side docks, regions, and positions beside
//! groups.

use serde::{Deserialize, Serialize};

use crate::PanelId;
use crate::model::tree::{Axis, Zone};

/// One of the three collapsible docks around the center.
#[derive(Copy, Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Left,
    Right,
    Bottom,
}

impl Side {
    /// Every side, in the order their regions are listed.
    pub const ALL: [Self; 3] = [Self::Left, Self::Right, Self::Bottom];

    /// Returns the axis a side dock is sized along.
    pub(crate) const fn axis(self) -> Axis {
        match self {
            Self::Left | Self::Right => Axis::Row,
            Self::Bottom => Axis::Column,
        }
    }

    /// Returns the size in CSS pixels that a side dock starts with.
    pub const fn default_size(self) -> f32 {
        match self {
            Self::Left => 240.0,
            Self::Right => 400.0,
            Self::Bottom => 240.0,
        }
    }

    /// Returns the name a menu shows for it.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Left => "left sidebar",
            Self::Right => "right sidebar",
            Self::Bottom => "bottom dock",
        }
    }

    /// Returns the name a style sheet selects it by.
    pub const fn key(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Right => "right",
            Self::Bottom => "bottom",
        }
    }
}

/// A part of the dock that has its own split tree. This is either the center or a side dock.
#[derive(Copy, Clone, PartialEq, Eq, Hash, Debug)]
pub enum Region {
    Center,
    Side(Side),
}

impl Region {
    /// Every region, in layout order.
    pub const ALL: [Self; 4] = [
        Self::Center,
        Self::Side(Side::Left),
        Self::Side(Side::Right),
        Self::Side(Side::Bottom),
    ];

    /// Returns the name a style sheet selects it by.
    pub const fn key(self) -> &'static str {
        match self {
            Self::Center => "center",
            Self::Side(side) => side.key(),
        }
    }
}

/// A side of a group, for splitting it.
#[derive(Copy, Clone, PartialEq, Eq, Hash, Debug)]
pub enum Edge {
    Left,
    Right,
    Top,
    Bottom,
}

impl Edge {
    pub(crate) const fn zone(self) -> Zone {
        match self {
            Self::Left => Zone::Left,
            Self::Right => Zone::Right,
            Self::Top => Zone::Top,
            Self::Bottom => Zone::Bottom,
        }
    }
}

/// Where a panel is added or moved to.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum Place {
    /// A new tab in the center group that was focused last, or in the first center group.
    ///
    /// When the center is empty, the panel gets a new group.
    Center,
    /// A new tab in the first group of the side dock. The side dock is created if it doesn't exist.
    Side(Side),
    /// A new tab in the group that shows this panel, or in the center if the panel is not in the
    /// dock.
    Group(PanelId),
    /// A new group beside the group that shows this panel, taking half of that group's space.
    ///
    /// If the panel is not in the dock, the center is used.
    Split(PanelId, Edge),
}
