//! The places where the dock's API can put panels: the group focused last, and positions in or
//! beside the group of another panel.

use crate::PanelId;
use crate::model::tree::Zone;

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
    /// A new tab in the group focused last, or in the first group.
    ///
    /// In an empty dock, the panel gets a new group that fills it.
    Focused,
    /// A new tab in the group that shows this panel, or [`Place::Focused`] if the panel is not in
    /// the dock.
    Group(PanelId),
    /// A new group beside the group that shows this panel, taking half of that group's room.
    ///
    /// If the panel is not in the dock, this is [`Place::Focused`].
    Split(PanelId, Edge),
}
