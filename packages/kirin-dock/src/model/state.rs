//! The whole layout as a single value: one split tree with its lengths in pixels.

use serde::{Deserialize, Serialize};

use crate::PanelId;
use crate::model::geometry::{EDGE_SHARE, arrange};
use crate::model::ops::{Beside, place_beside, prune};
use crate::model::place::{Edge, Place};
use crate::model::tree::{Axis, Group, Node, NodeId, Zone, fit};

/// Size in CSS pixels that a new layout is built for, until a dock fits it to its own size.
const NOMINAL_SIZE: (f64, f64) = (1280.0, 800.0);

/// Where a dragged panel was dropped, in terms of the layout.
#[derive(Copy, Clone, PartialEq, Debug)]
pub enum Landing {
    /// Into a group's tabs, at `index` when dropped on its tab bar.
    Into { group: NodeId, index: Option<usize> },
    /// In a new group on one side of a group.
    Beside { group: NodeId, zone: Zone },
    /// In a new group along an edge of the whole dock.
    Edge(Edge),
    /// Into a dock without panels.
    Empty,
}

/// The layout of a dock: panel placement, group splits and their lengths.
///
/// A session saves it with serde, and [`Dock::load`] restores it.
///
/// [`Dock::load`]: crate::Dock::load
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct DockState {
    pub(crate) root: Option<Node>,
    /// Size of the dock in CSS pixels that the split lengths are fitted to.
    pub(crate) size: (f64, f64),
}

impl Default for DockState {
    fn default() -> Self {
        Self {
            root: None,
            size: NOMINAL_SIZE,
        }
    }
}

impl DockState {
    /// Creates an empty layout.
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns this layout with `panel` added at `place`, for building a default layout.
    #[must_use]
    pub fn with(mut self, panel: PanelId, place: Place) -> Self {
        self.add(panel, place, None);
        self
    }

    /// Returns this layout with the group of `panel` `length` CSS pixels long along its split.
    ///
    /// The other children of the split make up the difference, the longest first. Nothing changes
    /// if the panel is not in the layout or its group fills the whole dock.
    #[must_use]
    pub fn with_length(mut self, panel: PanelId, length: f64) -> Self {
        let Some(group) = self.group_of(panel).map(|g| g.id) else {
            return self;
        };
        let size = self.size;
        let Some(root) = &mut self.root else {
            return self;
        };
        if let Some((
            Node::Split {
                axis,
                children,
                sizes,
                ..
            },
            index,
        )) = root.parent_of(group)
        {
            let total: f64 = sizes.iter().sum();
            let others: Vec<usize> = (0..sizes.len()).filter(|i| *i != index).collect();
            let lengths: Vec<f64> = others.iter().map(|i| sizes[*i]).collect();
            let mins: Vec<f64> = others
                .iter()
                .map(|i| children[*i].min_along(*axis))
                .collect();
            let length = length.max(children[index].min_along(*axis));
            for (at, fitted) in others.iter().zip(fit(&lengths, &mins, total - length)) {
                sizes[*at] = fitted;
            }
            sizes[index] = length;
        }
        root.fit(size);
        self
    }

    /// Returns every panel in layout order.
    pub fn panels(&self) -> Vec<PanelId> {
        self.groups()
            .into_iter()
            .flat_map(|g| g.tabs.iter().copied())
            .collect()
    }

    /// Returns true if `panel` is in this layout.
    pub fn contains(&self, panel: PanelId) -> bool {
        self.group_of(panel).is_some()
    }

    /// Checks that a dock can show this layout.
    ///
    /// A panel or id may not appear twice, a group may not be empty, and a split must be well
    /// formed. The size must be finite and positive.
    ///
    /// # Errors
    ///
    /// Returns the first problem found.
    pub fn validate(&self) -> Result<(), String> {
        if let Some(root) = &self.root {
            root.validate(&mut Vec::new(), &mut Vec::new())?;
        }
        let (w, h) = self.size;
        if !(w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0) {
            return Err("the layout has an invalid size".to_owned());
        }
        Ok(())
    }

    /// Fits the split lengths to a dock `size` pixels large.
    ///
    /// The longest child of each split takes the change (see [`fit`]).
    pub(crate) fn fit(&mut self, size: (f64, f64)) {
        self.size = size;
        if let Some(root) = &mut self.root {
            root.fit(size);
        }
    }

    /// Returns every group, in reading order.
    pub(crate) fn groups(&self) -> Vec<&Group> {
        let mut out = Vec::new();
        if let Some(root) = &self.root {
            root.groups(&mut out);
        }
        out
    }

    /// Returns the group `panel` is a tab of.
    pub(crate) fn group_of(&self, panel: PanelId) -> Option<&Group> {
        self.groups().into_iter().find(|g| g.tabs.contains(&panel))
    }

    /// Returns the group called `id`.
    pub(crate) fn group(&self, id: NodeId) -> Option<&Group> {
        self.groups().into_iter().find(|g| g.id == id)
    }

    pub(crate) fn group_mut(&mut self, id: NodeId) -> Option<&mut Group> {
        self.root.as_mut()?.group_mut(id)
    }

    /// Returns the split called `id`.
    pub(crate) fn split(&self, id: NodeId) -> Option<&Node> {
        self.root.as_ref()?.split(id)
    }

    /// Gives the children of split `id` new lengths, and fits what is inside them.
    pub(crate) fn resize(&mut self, id: NodeId, lengths: Vec<f64>) {
        if let Some(Node::Split { sizes, .. }) = self.root.as_mut().and_then(|r| r.split_mut(id)) {
            *sizes = lengths;
        }
        self.fit(self.size);
    }

    /// Returns a function that names new nodes, one past the largest id in use.
    fn minter(&self) -> impl FnMut() -> NodeId + use<> {
        let mut next = self.root.as_ref().map_or(0, Node::max_id);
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
    pub(crate) fn retain(&mut self, keep: impl Fn(PanelId) -> bool) {
        self.root = self.root.take().and_then(|root| prune(root, &keep));
        self.fit(self.size);
    }

    /// Adds `panel` at `place`, moving it if it is already here.
    ///
    /// `focused` is the group that a [`Place::Focused`] joins, if it still exists.
    pub(crate) fn add(&mut self, panel: PanelId, place: Place, focused: Option<NodeId>) {
        // The anchor is read before the panel leaves, since the panel may be its anchor's only
        // neighbour. A place relative to the panel itself is the focused group.
        let anchor = |state: &Self, other: PanelId| {
            (other != panel)
                .then(|| state.group_of(other).map(|g| g.id))
                .flatten()
        };
        let target = match place {
            Place::Group(other) => anchor(self, other).map(|group| (group, Zone::Center)),
            Place::Split(other, edge) => anchor(self, other).map(|group| (group, edge.zone())),
            Place::Focused => None,
        };
        self.remove(panel);
        match target {
            Some((group, Zone::Center)) if self.group(group).is_some() => {
                self.group_mut(group)
                    .expect("group exists")
                    .insert(panel, None);
            }
            Some((group, zone)) if self.group(group).is_some() => {
                self.split_beside(group, zone, 0.5, panel)
            }
            _ => {
                let target = focused
                    .filter(|g| self.group(*g).is_some())
                    .or_else(|| self.root.as_ref().map(|r| r.first_group().id));
                match target {
                    Some(group) => self.group_mut(group).expect("group").insert(panel, None),
                    None => self.root = Some(Node::Group(Group::new(self.minter()(), panel))),
                }
            }
        }
    }

    /// Puts `panel` in a new group beside node `node`, taking `share` of its room.
    ///
    /// The node is a group or the root.
    fn split_beside(&mut self, node: NodeId, zone: Zone, share: f64, panel: PanelId) {
        let Some(axis) = zone.axis() else {
            return;
        };
        let along = |rect: (f64, f64)| match axis {
            Axis::Row => rect.0,
            Axis::Column => rect.1,
        };
        let room = match &self.root {
            Some(root) if root.id() == node => along(self.size),
            _ => arrange(self, self.size)
                .group(node)
                .map_or(0.0, |g| along((g.rect.w, g.rect.h))),
        };
        let mut mint = self.minter();
        let mut fresh = Some(Group::new(mint(), panel));
        let at = Beside {
            node,
            zone,
            room,
            share,
        };
        self.root = self
            .root
            .take()
            .map(|root| place_beside(root, at, &mut fresh, &mut mint))
            .or_else(|| fresh.take().map(Node::Group));
        // Merges the new split into a parent running the same way.
        self.retain(|_| true);
    }

    /// Moves `panel` to `index` among its group's tabs.
    pub(crate) fn reorder(&mut self, panel: PanelId, index: usize) {
        if let Some(id) = self.group_of(panel).map(|g| g.id) {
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
            return self.land(panel, landing);
        }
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
                self.split_beside(group, zone, 0.5, panel);
                true
            }
            Landing::Edge(edge) => {
                self.land_at_edge(panel, edge);
                true
            }
            Landing::Empty => {
                self.add(panel, Place::Focused, None);
                true
            }
        }
    }

    /// Carries out a drop of `panel`, and returns true if it changed the layout.
    ///
    /// A drop changes nothing when it puts a panel into its own group, or beside a group that holds
    /// only that panel.
    pub(crate) fn land(&mut self, panel: PanelId, landing: Landing) -> bool {
        let Some(from) = self.group_of(panel).map(|g| (g.id, g.tabs.len())) else {
            return false;
        };
        match landing {
            Landing::Into { group, index } if group == from.0 => match index {
                Some(index) => {
                    self.reorder(panel, index);
                    true
                }
                None => false,
            },
            Landing::Into { group, index } => {
                if self.group(group).is_none() {
                    return false;
                }
                self.remove(panel);
                self.group_mut(group)
                    .expect("a group keeps its id when another loses a tab")
                    .insert(panel, index);
                true
            }
            Landing::Beside { group, zone } => {
                if zone == Zone::Center {
                    return self.land(panel, Landing::Into { group, index: None });
                }
                if (group == from.0 && from.1 == 1) || self.group(group).is_none() {
                    return false;
                }
                self.remove(panel);
                self.split_beside(group, zone, 0.5, panel);
                true
            }
            Landing::Edge(edge) => {
                self.remove(panel);
                self.land_at_edge(panel, edge);
                true
            }
            Landing::Empty => {
                self.add(panel, Place::Focused, None);
                true
            }
        }
    }

    /// Puts `panel`, which is not in the layout, in a new group along `edge` of the dock.
    fn land_at_edge(&mut self, panel: PanelId, edge: Edge) {
        match self.root.as_ref().map(Node::id) {
            Some(root) => self.split_beside(root, edge.zone(), EDGE_SHARE, panel),
            None => self.add(panel, Place::Focused, None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Returns the three columns: panel 2 on the left, 1 in the middle, and 3 and 4 on the right.
    fn columns() -> DockState {
        DockState::new()
            .with(1, Place::Focused)
            .with(2, Place::Split(1, Edge::Left))
            .with(3, Place::Split(1, Edge::Right))
            .with(4, Place::Group(3))
            .with_length(2, 240.0)
            .with_length(3, 400.0)
    }

    fn widths(state: &DockState) -> Vec<f64> {
        let arranged = arrange(state, state.size);
        arranged.groups.iter().map(|g| g.rect.w).collect()
    }

    #[test]
    fn building_a_layout_places_every_panel() {
        let state = columns();
        assert_eq!(state.panels(), [2, 1, 3, 4]);
        assert_eq!(state.group_of(4).unwrap().tabs, [3, 4]);
        assert_eq!(widths(&state), [240.0, 640.0, 400.0]);
        state.validate().unwrap();
    }

    #[test]
    fn a_resized_dock_resizes_only_the_largest_column() {
        let mut state = columns();
        state.fit((1600.0, 800.0));
        assert_eq!(widths(&state), [240.0, 960.0, 400.0]);
        state.fit((1000.0, 800.0));
        assert_eq!(widths(&state), [240.0, 360.0, 400.0]);
    }

    #[test]
    fn removing_a_column_gives_its_room_to_the_largest_one_left() {
        let mut state = columns();
        assert!(state.remove(1));
        assert_eq!(widths(&state), [240.0, 1040.0]);
        assert!(!state.remove(1));
        state.validate().unwrap();
    }

    #[test]
    fn removing_the_last_panel_empties_the_layout() {
        let mut state = DockState::new().with(1, Place::Focused);
        state.remove(1);
        assert!(state.root.is_none());
        state.add(9, Place::Focused, None);
        assert_eq!(state.panels(), [9]);
    }

    #[test]
    fn a_focused_place_joins_the_focused_group_or_the_first() {
        let mut state = columns();
        let right = state.group_of(3).unwrap().id;
        state.add(6, Place::Focused, Some(right));
        assert_eq!(state.group_of(6).unwrap().tabs, [3, 4, 6]);
        state.add(7, Place::Focused, Some(999));
        assert_eq!(state.group_of(7).unwrap().tabs, [2, 7]);
        // A place relative to a panel that is not here is the focused group.
        state.add(8, Place::Group(42), Some(right));
        assert_eq!(state.group_of(8).unwrap().tabs, [3, 4, 6, 8]);
    }

    #[test]
    fn a_panel_from_another_dock_joins_a_group_or_splits_beside_it() {
        let mut state = columns();
        let right = state.group_of(3).unwrap().id;
        assert!(state.receive(
            9,
            Landing::Into {
                group: right,
                index: Some(0)
            }
        ));
        assert_eq!(state.group_of(9).unwrap().tabs, [9, 3, 4]);
        let middle = state.group_of(1).unwrap().id;
        assert!(state.receive(
            10,
            Landing::Beside {
                group: middle,
                zone: Zone::Right
            }
        ));
        assert_eq!(state.group_of(10).unwrap().tabs, [10]);
        assert_eq!(widths(&state), [240.0, 320.0, 320.0, 400.0]);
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
    fn a_drop_at_an_edge_of_the_dock_spans_it() {
        let mut state = columns();
        assert!(state.land(4, Landing::Edge(Edge::Bottom)));
        let arranged = arrange(&state, state.size);
        let bottom = arranged.group_of(4).unwrap().rect;
        assert_eq!((bottom.x, bottom.w, bottom.h), (0.0, 1280.0, 200.0));
        assert_eq!(arranged.group_of(3).unwrap().rect.h, 600.0);
        // A second drop at the bottom joins the same column rather than nesting another.
        assert!(state.receive(5, Landing::Edge(Edge::Bottom)));
        let Some(Node::Split { axis, children, .. }) = &state.root else {
            panic!("a split")
        };
        assert_eq!((*axis, children.len()), (Axis::Column, 3));
        state.validate().unwrap();
    }

    #[test]
    fn splitting_beside_a_panel_halves_its_group() {
        let state = columns().with(5, Place::Split(3, Edge::Bottom));
        assert_eq!(state.group_of(5).unwrap().tabs, [5]);
        let arranged = arrange(&state, state.size);
        assert_eq!(arranged.group_of(5).unwrap().rect.h, 400.0);
        assert_eq!(arranged.group_of(3).unwrap().rect.h, 400.0);
        state.validate().unwrap();
    }

    #[test]
    fn dropping_a_lone_panel_beside_its_own_group_does_nothing() {
        let mut state = columns();
        let own = state.group_of(1).unwrap().id;
        let before = state.clone();
        assert!(!state.land(
            1,
            Landing::Beside {
                group: own,
                zone: Zone::Left
            }
        ));
        assert!(!state.land(
            1,
            Landing::Into {
                group: own,
                index: None
            }
        ));
        assert_eq!(state, before);
    }

    #[test]
    fn dropping_beside_its_own_group_splits_it() {
        let mut state = columns();
        let own = state.group_of(4).unwrap().id;
        assert!(state.land(
            4,
            Landing::Beside {
                group: own,
                zone: Zone::Bottom,
            },
        ));
        assert_ne!(state.group_of(4).unwrap().id, own);
        assert_eq!(state.group_of(3).unwrap().tabs, [3]);
        state.validate().unwrap();
    }

    #[test]
    fn reordering_moves_a_tab() {
        let mut state = columns();
        state.reorder(4, 0);
        assert_eq!(state.group_of(3).unwrap().tabs, [4, 3]);
    }

    #[test]
    fn validation_rejects_duplicates_and_bad_shapes() {
        let mut state = DockState::new().with(1, Place::Focused);
        if let Some(Node::Group(group)) = &mut state.root {
            group.tabs.push(1);
        }
        assert!(state.validate().unwrap_err().contains("twice"));

        let mut state = DockState::new().with(1, Place::Focused);
        if let Some(Node::Group(group)) = &mut state.root {
            group.active = 99;
        }
        assert!(state.validate().is_err());

        let mut state = columns();
        if let Some(Node::Split { sizes, .. }) = &mut state.root {
            sizes.pop();
        }
        assert!(state.validate().is_err());

        let mut state = columns();
        state.size.0 = f64::NAN;
        assert!(state.validate().is_err());
    }

    #[test]
    fn serde_round_trip() {
        let state = columns().with(5, Place::Split(1, Edge::Bottom));
        let text = serde_json::to_string(&state).unwrap();
        let back: DockState = serde_json::from_str(&text).unwrap();
        assert_eq!(back, state);
        back.validate().unwrap();
    }

    #[test]
    fn new_nodes_are_named_past_every_loaded_one() {
        let mut state = columns();
        let before: Vec<NodeId> = state.groups().iter().map(|g| g.id).collect();
        state.add(6, Place::Split(1, Edge::Top), None);
        let id = state.group_of(6).unwrap().id;
        assert!(before.iter().all(|b| *b < id));
        state.validate().unwrap();
    }
}
