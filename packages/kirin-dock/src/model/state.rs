//! The whole layout as a single value: the center's tree and the three side docks.

use serde::{Deserialize, Serialize};

use crate::PanelId;
use crate::model::ops::{Beside, place_beside, prune};
use crate::model::place::{Place, Region, Side};
use crate::model::tree::{Group, Node, NodeId, Zone};

/// A side dock, with its tree, its size and whether it is open.
///
/// The tree is none once its last panel leaves. The size in CSS pixels along its axis is kept while
/// the dock is collapsed or gone.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct SideDock {
    pub(crate) root: Option<Node>,
    pub(crate) size: f32,
    pub(crate) open: bool,
}

impl SideDock {
    fn new(side: Side) -> Self {
        Self {
            root: None,
            size: side.default_size(),
            open: true,
        }
    }
}

/// Where a dragged panel was dropped, in terms of the layout.
#[derive(Copy, Clone, PartialEq, Debug)]
pub enum Landing {
    /// Into a group's tabs, at `index` when dropped on its tab bar.
    Into { group: NodeId, index: Option<usize> },
    /// In a new group on one side of a group.
    Beside { group: NodeId, zone: Zone },
    /// Into a side dock that is collapsed or gone.
    Side(Side),
    /// Into the empty center.
    Center,
}

/// The layout of a dock: panel placement, group splits and sizes, and open side docks.
///
/// A session saves it with serde, and [`Dock::load`] restores it.
///
/// [`Dock::load`]: crate::Dock::load
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct DockState {
    pub(crate) center: Option<Node>,
    pub(crate) left: SideDock,
    pub(crate) right: SideDock,
    pub(crate) bottom: SideDock,
}

impl Default for DockState {
    fn default() -> Self {
        Self {
            center: None,
            left: SideDock::new(Side::Left),
            right: SideDock::new(Side::Right),
            bottom: SideDock::new(Side::Bottom),
        }
    }
}

impl DockState {
    /// Creates an empty layout: an empty center, with every side dock gone at its default size.
    pub fn new() -> Self {
        Self::default()
    }

    /// This layout with `panel` added at `place`, for building a default layout.
    #[must_use]
    pub fn with(mut self, panel: PanelId, place: Place) -> Self {
        self.add(panel, place, None);
        self
    }

    /// This layout with a side dock `size` CSS pixels large.
    #[must_use]
    pub fn with_side_size(mut self, side: Side, size: f32) -> Self {
        self.side_mut(side).size = size.max(0.0);
        self
    }

    /// This layout with a side dock open or collapsed.
    #[must_use]
    pub fn with_side_open(mut self, side: Side, open: bool) -> Self {
        self.side_mut(side).open = open;
        self
    }

    /// Returns every panel in layout order: the center first, then the left, right and bottom
    /// docks.
    pub fn panels(&self) -> Vec<PanelId> {
        self.groups()
            .into_iter()
            .flat_map(|(_, g)| g.tabs.iter().copied())
            .collect()
    }

    /// Returns true if `panel` is in this layout.
    pub fn contains(&self, panel: PanelId) -> bool {
        self.group_of(panel).is_some()
    }

    /// Checks that a dock can show this layout.
    ///
    /// A panel or id may not appear twice, a group may not be empty, and a split must be well
    /// formed. A side dock's size must be finite and not negative.
    ///
    /// # Errors
    ///
    /// Returns the first problem found.
    pub fn validate(&self) -> Result<(), String> {
        let (mut panels, mut ids) = (Vec::new(), Vec::new());
        for region in Region::ALL {
            if let Some(root) = self.root(region) {
                root.validate(&mut panels, &mut ids)?;
            }
        }
        for side in Side::ALL {
            let size = self.side(side).size;
            if !size.is_finite() || size < 0.0 {
                return Err(format!("the {} has an invalid size", side.label()));
            }
        }
        Ok(())
    }

    pub(crate) fn side(&self, side: Side) -> &SideDock {
        match side {
            Side::Left => &self.left,
            Side::Right => &self.right,
            Side::Bottom => &self.bottom,
        }
    }

    pub(crate) fn side_mut(&mut self, side: Side) -> &mut SideDock {
        match side {
            Side::Left => &mut self.left,
            Side::Right => &mut self.right,
            Side::Bottom => &mut self.bottom,
        }
    }

    pub(crate) fn root(&self, region: Region) -> Option<&Node> {
        match region {
            Region::Center => self.center.as_ref(),
            Region::Side(side) => self.side(side).root.as_ref(),
        }
    }

    fn root_slot(&mut self, region: Region) -> &mut Option<Node> {
        match region {
            Region::Center => &mut self.center,
            Region::Side(side) => &mut self.side_mut(side).root,
        }
    }

    /// Returns every group with its region, in layout order.
    pub(crate) fn groups(&self) -> Vec<(Region, &Group)> {
        let mut out = Vec::new();
        for region in Region::ALL {
            if let Some(root) = self.root(region) {
                let mut groups = Vec::new();
                root.groups(&mut groups);
                out.extend(groups.into_iter().map(|g| (region, g)));
            }
        }
        out
    }

    /// Returns the group `panel` is a tab of, with its region.
    pub(crate) fn group_of(&self, panel: PanelId) -> Option<(Region, &Group)> {
        self.groups()
            .into_iter()
            .find(|(_, g)| g.tabs.contains(&panel))
    }

    /// Returns the group called `id`, with its region.
    pub(crate) fn group(&self, id: NodeId) -> Option<(Region, &Group)> {
        self.groups().into_iter().find(|(_, g)| g.id == id)
    }

    pub(crate) fn group_mut(&mut self, id: NodeId) -> Option<&mut Group> {
        let region = self.group(id)?.0;
        self.root_slot(region).as_mut()?.group_mut(id)
    }

    /// Returns the shares of the split called `split`, for editing.
    pub(crate) fn sizes_mut(&mut self, split: NodeId) -> Option<&mut Vec<f64>> {
        Region::ALL
            .into_iter()
            .find(|r| self.root(*r).is_some_and(|n| n.contains(split)))
            .and_then(|r| self.root_slot(r).as_mut()?.sizes_mut(split))
    }

    /// Returns the split called `id`.
    pub(crate) fn split(&self, id: NodeId) -> Option<&Node> {
        Region::ALL
            .into_iter()
            .find_map(|r| self.root(r).and_then(|n| n.split(id)))
    }

    /// Returns a function that names new nodes, one past the largest id in use.
    fn minter(&self) -> impl FnMut() -> NodeId + use<> {
        let mut next = Region::ALL
            .into_iter()
            .filter_map(|r| self.root(r).map(Node::max_id))
            .max()
            .unwrap_or(0);
        move || {
            next += 1;
            next
        }
    }

    /// Takes `panel` out, folding away whatever that empties. Answers whether it was here.
    pub(crate) fn remove(&mut self, panel: PanelId) -> bool {
        let here = self.contains(panel);
        if here {
            self.retain(|p| p != panel);
        }
        here
    }

    /// Keeps the panels `keep` accepts and folds away whatever that empties.
    ///
    /// An empty side dock goes but keeps its size. An empty center becomes none.
    pub(crate) fn retain(&mut self, keep: impl Fn(PanelId) -> bool) {
        for region in Region::ALL {
            let slot = self.root_slot(region);
            *slot = slot.take().and_then(|root| prune(root, &keep));
        }
    }

    /// Adds `panel` at `place`, moving it if it is already here.
    ///
    /// `near` is the group that a [`Place::Center`] prefers, when it is in the center. Returns the
    /// region the panel went to.
    pub(crate) fn add(&mut self, panel: PanelId, place: Place, near: Option<NodeId>) -> Region {
        let mut mint = self.minter();
        // Where the panel goes is read before it leaves, since it may be its own anchor's
        // neighbour; a place relative to the panel itself is the center.
        let anchor = |state: &Self, other: PanelId| {
            (other != panel)
                .then(|| state.group_of(other).map(|(_, g)| g.id))
                .flatten()
        };
        let place = match place {
            Place::Group(other) => anchor(self, other).map_or(Target::Center, Target::Into),
            Place::Split(other, edge) => anchor(self, other)
                .map_or(Target::Center, |group| Target::Beside(group, edge.zone())),
            Place::Center => Target::Center,
            Place::Side(side) => Target::Side(side),
        };
        self.remove(panel);
        match place {
            Target::Into(group) if self.group(group).is_some() => {
                self.group_mut(group)
                    .expect("group exists")
                    .insert(panel, None);
                self.group(group).expect("group exists").0
            }
            Target::Beside(group, zone) if self.group(group).is_some() => {
                self.split_beside(group, zone, Group::new(mint(), panel), &mut mint)
            }
            Target::Side(side) => {
                let id = mint();
                let dock = self.side_mut(side);
                match &mut dock.root {
                    Some(root) => {
                        let first = root.first_group().id;
                        root.group_mut(first)
                            .expect("first group")
                            .insert(panel, None);
                    }
                    None => {
                        dock.root = Some(Node::Group(Group::new(id, panel)));
                        dock.open = true;
                    }
                }
                Region::Side(side)
            }
            _ => {
                let id = mint();
                let target = near
                    .filter(|g| matches!(self.group(*g), Some((Region::Center, _))))
                    .or_else(|| self.center.as_ref().map(|c| c.first_group().id));
                match target {
                    Some(group) => self.group_mut(group).expect("group").insert(panel, None),
                    None => self.center = Some(Node::Group(Group::new(id, panel))),
                }
                Region::Center
            }
        }
    }

    /// Puts `fresh` beside the group `group`, in whichever region holds it.
    fn split_beside(
        &mut self,
        group: NodeId,
        zone: Zone,
        fresh: Group,
        mint: &mut dyn FnMut() -> NodeId,
    ) -> Region {
        let region = self.group(group).map_or(Region::Center, |(r, _)| r);
        let at = Beside {
            node: group,
            zone,
            share: 0.5,
        };
        let slot = self.root_slot(region);
        let mut fresh = Some(fresh);
        *slot = slot
            .take()
            .map(|root| place_beside(root, at, &mut fresh, mint));
        if let Some(fresh) = fresh {
            *slot = Some(Node::Group(fresh));
        }
        region
    }

    /// Moves `panel` to `index` among its group's tabs.
    pub(crate) fn reorder(&mut self, panel: PanelId, index: usize) {
        if let Some(id) = self.group_of(panel).map(|(_, g)| g.id) {
            self.group_mut(id)
                .expect("group")
                .insert(panel, Some(index));
        }
    }

    /// Takes in `panel`, which is not in this layout, where `landing` says.
    ///
    /// Returns true if the panel went somewhere.
    pub(crate) fn receive(&mut self, panel: PanelId, landing: Landing) -> bool {
        if self.contains(panel) {
            return self.land(panel, landing).is_some();
        }
        let mut mint = self.minter();
        match landing {
            Landing::Into { group, index } => match self.group_mut(group) {
                Some(target) => {
                    target.insert(panel, index);
                    true
                }
                None => false,
            },
            Landing::Beside { group, zone } => {
                if self.group(group).is_none() {
                    return false;
                }
                if zone == Zone::Center {
                    return self.receive(panel, Landing::Into { group, index: None });
                }
                self.split_beside(group, zone, Group::new(mint(), panel), &mut mint);
                true
            }
            Landing::Side(side) => {
                self.add(panel, Place::Side(side), None);
                self.side_mut(side).open = true;
                true
            }
            Landing::Center => {
                self.add(panel, Place::Center, None);
                true
            }
        }
    }

    /// Carries out a drop of `panel` and returns the region the panel ended up in.
    ///
    /// Returns `None` when the drop changes nothing, such as dropping a panel into its own group or
    /// beside a group that holds only that panel.
    pub(crate) fn land(&mut self, panel: PanelId, landing: Landing) -> Option<Region> {
        let from = self.group_of(panel).map(|(_, g)| (g.id, g.tabs.len()))?;
        let mut mint = self.minter();
        match landing {
            Landing::Into { group, index } if group == from.0 => {
                self.reorder(panel, index?);
                self.group(group).map(|(r, _)| r)
            }
            Landing::Into { group, index } => {
                self.group(group)?;
                self.remove(panel);
                self.group_mut(group)?.insert(panel, index);
                self.group(group).map(|(r, _)| r)
            }
            Landing::Beside { group, zone } => {
                if zone == Zone::Center {
                    return self.land(panel, Landing::Into { group, index: None });
                }
                if group == from.0 && from.1 == 1 {
                    return None;
                }
                self.group(group)?;
                self.remove(panel);
                Some(self.split_beside(group, zone, Group::new(mint(), panel), &mut mint))
            }
            Landing::Side(side) => {
                let region = self.add(panel, Place::Side(side), None);
                self.side_mut(side).open = true;
                Some(region)
            }
            Landing::Center => Some(self.add(panel, Place::Center, None)),
        }
    }
}

/// A [`Place`] resolved against the layout before the panel leaves it.
enum Target {
    Into(NodeId),
    Beside(NodeId, Zone),
    Side(Side),
    Center,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::place::Edge;

    fn default_layout() -> DockState {
        DockState::new()
            .with(1, Place::Center)
            .with(2, Place::Side(Side::Left))
            .with(3, Place::Side(Side::Right))
            .with(4, Place::Group(3))
            .with_side_size(Side::Right, 360.0)
    }

    #[test]
    fn building_a_layout_places_every_panel() {
        let state = default_layout();
        assert_eq!(state.panels(), [1, 2, 3, 4]);
        assert_eq!(state.group_of(4).unwrap().0, Region::Side(Side::Right));
        assert_eq!(state.group_of(4).unwrap().1.tabs, [3, 4]);
        assert_eq!(state.side(Side::Right).size, 360.0);
        assert!(state.side(Side::Bottom).root.is_none());
        state.validate().unwrap();
    }

    #[test]
    fn removing_the_last_panel_of_a_side_removes_the_side_but_keeps_its_size() {
        let mut state = default_layout();
        assert!(state.remove(2));
        assert!(state.side(Side::Left).root.is_none());
        assert_eq!(state.side(Side::Left).size, Side::Left.default_size());
        assert!(!state.remove(2));
    }

    #[test]
    fn a_panel_from_another_dock_joins_a_group_or_splits_beside_it() {
        let mut state = default_layout();
        let right = state.group_of(3).unwrap().1.id;
        assert!(state.receive(
            9,
            Landing::Into {
                group: right,
                index: Some(0)
            }
        ));
        assert_eq!(state.group_of(9).unwrap().1.tabs, [9, 3, 4]);
        let center = state.group_of(1).unwrap().1.id;
        assert!(state.receive(
            10,
            Landing::Beside {
                group: center,
                zone: Zone::Right
            }
        ));
        assert_eq!(state.group_of(10).unwrap().1.tabs, [10]);
        assert!(!state.receive(
            11,
            Landing::Into {
                group: 999,
                index: None
            }
        ));
        state.validate().unwrap();
    }

    #[test]
    fn removing_the_last_center_panel_leaves_an_empty_center() {
        let mut state = default_layout();
        state.remove(1);
        assert!(state.center.is_none());
        state.add(9, Place::Center, None);
        assert_eq!(state.group_of(9).unwrap().0, Region::Center);
    }

    #[test]
    fn center_prefers_the_group_it_is_told() {
        let mut state = default_layout().with(5, Place::Split(1, Edge::Right));
        let right = state.group_of(5).unwrap().1.id;
        state.add(6, Place::Center, Some(right));
        assert_eq!(state.group_of(6).unwrap().1.id, right);
        // A group outside the center is not taken.
        let side = state.group_of(3).unwrap().1.id;
        state.add(7, Place::Center, Some(side));
        assert_eq!(state.group_of(7).unwrap().1.tabs, [1, 7]);
    }

    #[test]
    fn splitting_beside_a_panel_makes_a_group_in_its_region() {
        let state = default_layout().with(5, Place::Split(3, Edge::Bottom));
        let (region, group) = state.group_of(5).unwrap();
        assert_eq!(region, Region::Side(Side::Right));
        assert_eq!(group.tabs, [5]);
        assert!(matches!(
            state.side(Side::Right).root,
            Some(Node::Split {
                axis: crate::model::tree::Axis::Column,
                ..
            })
        ));
        state.validate().unwrap();
    }

    #[test]
    fn a_place_relative_to_a_missing_panel_is_the_center() {
        let state = DockState::new().with(1, Place::Group(42));
        assert_eq!(state.group_of(1).unwrap().0, Region::Center);
    }

    #[test]
    fn moving_a_panel_out_of_a_side_and_back() {
        let mut state = default_layout();
        let center = state.group_of(1).unwrap().1.id;
        let region = state.land(
            2,
            Landing::Into {
                group: center,
                index: Some(0),
            },
        );
        assert_eq!(region, Some(Region::Center));
        assert_eq!(state.group_of(1).unwrap().1.tabs, [2, 1]);
        assert!(state.side(Side::Left).root.is_none());
        let region = state.land(2, Landing::Side(Side::Left));
        assert_eq!(region, Some(Region::Side(Side::Left)));
        assert!(state.side(Side::Left).open);
        state.validate().unwrap();
    }

    #[test]
    fn dropping_a_lone_panel_beside_its_own_group_does_nothing() {
        let mut state = default_layout();
        let own = state.group_of(1).unwrap().1.id;
        let before = state.clone();
        assert_eq!(
            state.land(
                1,
                Landing::Beside {
                    group: own,
                    zone: Zone::Left
                }
            ),
            None
        );
        assert_eq!(state, before);
        assert_eq!(
            state.land(
                1,
                Landing::Into {
                    group: own,
                    index: None
                }
            ),
            None
        );
    }

    #[test]
    fn dropping_beside_its_own_group_splits_it() {
        let mut state = default_layout();
        let own = state.group_of(4).unwrap().1.id;
        state.land(
            4,
            Landing::Beside {
                group: own,
                zone: Zone::Bottom,
            },
        );
        let (_, group) = state.group_of(4).unwrap();
        assert_ne!(group.id, own);
        assert_eq!(state.group_of(3).unwrap().1.tabs, [3]);
        state.validate().unwrap();
    }

    #[test]
    fn dropping_the_last_panel_of_a_group_beside_another_folds_its_split() {
        let mut state = default_layout().with(5, Place::Split(1, Edge::Right));
        let target = state.group_of(1).unwrap().1.id;
        state.land(
            5,
            Landing::Beside {
                group: target,
                zone: Zone::Bottom,
            },
        );
        let Some(Node::Split { axis, children, .. }) = &state.center else {
            panic!("a split")
        };
        assert_eq!(*axis, crate::model::tree::Axis::Column);
        assert_eq!(children.len(), 2);
        state.validate().unwrap();
    }

    #[test]
    fn reordering_moves_a_tab() {
        let mut state = default_layout();
        state.reorder(4, 0);
        assert_eq!(state.group_of(3).unwrap().1.tabs, [4, 3]);
    }

    #[test]
    fn validation_rejects_duplicates_and_bad_shapes() {
        let mut state = default_layout();
        if let Some(Node::Group(group)) = &mut state.center {
            group.tabs.push(3);
        }
        assert!(state.validate().unwrap_err().contains("twice"));

        let mut state = default_layout();
        if let Some(Node::Group(group)) = &mut state.center {
            group.active = 99;
        }
        assert!(state.validate().is_err());

        let mut state = default_layout().with(5, Place::Split(1, Edge::Right));
        if let Some(Node::Split { sizes, .. }) = &mut state.center {
            sizes.pop();
        }
        assert!(state.validate().is_err());

        let mut state = default_layout();
        state.left.size = f32::NAN;
        assert!(state.validate().is_err());
    }

    #[test]
    fn serde_round_trip() {
        let state = default_layout()
            .with(5, Place::Split(1, Edge::Bottom))
            .with_side_open(Side::Right, false);
        let text = serde_json::to_string(&state).unwrap();
        let back: DockState = serde_json::from_str(&text).unwrap();
        assert_eq!(back, state);
        back.validate().unwrap();
    }

    #[test]
    fn new_nodes_are_named_past_every_loaded_one() {
        let mut state = default_layout().with(5, Place::Split(1, Edge::Right));
        let before: Vec<NodeId> = state.groups().iter().map(|(_, g)| g.id).collect();
        state.add(6, Place::Side(Side::Bottom), None);
        let id = state.group_of(6).unwrap().1.id;
        assert!(before.iter().all(|b| *b < id));
        state.validate().unwrap();
    }
}
