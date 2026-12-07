//! The dock's state, held in signals, and all the ways the host and the views change it.

mod actions;
mod persist;
mod sides;

pub(crate) use sides::MIN_SIDE;

use std::rc::Rc;

use zgui::prelude::*;

use crate::PanelId;
use crate::host::DockHost;
use crate::model::adapt::Adapt;
use crate::model::geometry::{Arranged, arrange};
use crate::model::place::Region;
use crate::model::state::DockState;
use crate::model::tree::NodeId;

/// A set of tab groups in splits, with collapsible left, right and bottom docks around them.
///
/// It is a handle made of signals, so it is `Copy`. Create it under the owner that should keep it,
/// show it with [`DockArea`](crate::DockArea), and change it through its methods. Getters are
/// tracked unless their documentation says otherwise.
///
/// A dock only holds panel ids. The [`DockHost`] given to its area describes the panels.
#[derive(Copy, Clone)]
pub struct Dock {
    pub(crate) state: RwSignal<DockState, LocalStorage>,
    focused: RwSignal<Option<PanelId>, LocalStorage>,
    /// Panels by when they were last active, most recent first.
    recent: RwSignal<Vec<PanelId>, LocalStorage>,
    /// The layout as rectangles, worked out once per change for every view that reads it.
    pub(crate) arranged: Memo<Arranged>,
    adapt: StoredValue<Adapt, LocalStorage>,
    /// Host of the area showing this dock. [`DockArea`](crate::DockArea) sets it.
    host: StoredValue<Option<Rc<DockHost>>, LocalStorage>,
    /// The area showing this dock while one is mounted, used to aim tabs dropped from another
    /// window.
    area: StoredValue<Option<crate::view::area::Area>, LocalStorage>,
}

impl Dock {
    /// Creates a dock showing `state`.
    ///
    /// A state from elsewhere should go through [`Dock::load`], which checks it.
    pub fn new(state: DockState) -> Self {
        let state = RwSignal::new_local(state);
        Self {
            state,
            focused: RwSignal::new_local(None),
            recent: RwSignal::new_local(Vec::new()),
            arranged: Memo::new(move |_| state.with(arrange)),
            adapt: StoredValue::new_local(Adapt::default()),
            host: StoredValue::new_local(None),
            area: StoredValue::new_local(None),
        }
    }

    /// Returns the focused panel, which is the panel last clicked in, chosen or activated.
    pub fn focused(self) -> Option<PanelId> {
        self.focused.get()
    }

    /// Returns every panel in layout order: the center first, then the left, right and bottom
    /// docks.
    pub fn panels(self) -> Vec<PanelId> {
        self.state.with(DockState::panels)
    }

    /// Returns true if `panel` is in this dock.
    pub fn contains(self, panel: PanelId) -> bool {
        self.state.with(|s| s.contains(panel))
    }

    /// Returns the region that `panel` is in.
    pub fn region_of(self, panel: PanelId) -> Option<Region> {
        self.state.with(|s| s.group_of(panel).map(|(r, _)| r))
    }

    /// Returns the tabs of the group that `panel` is in, in tab bar order.
    ///
    /// The result is empty if `panel` is not in this dock.
    pub fn group_of(self, panel: PanelId) -> Vec<PanelId> {
        self.state.with(|s| {
            s.group_of(panel)
                .map(|(_, g)| g.tabs.clone())
                .unwrap_or_default()
        })
    }

    /// Returns true if `panel` is the tab its group shows.
    pub fn is_shown(self, panel: PanelId) -> bool {
        self.state
            .with(|s| s.group_of(panel).is_some_and(|(_, g)| g.active == panel))
    }

    /// Returns the panels ordered by when they were last active, most recent first.
    pub fn recent(self) -> Vec<PanelId> {
        self.recent.get()
    }

    pub(crate) fn set_area(self, area: Option<crate::view::area::Area>) {
        self.area.set_value(area);
    }

    pub(crate) fn area(self) -> Option<crate::view::area::Area> {
        self.area.try_get_value().flatten()
    }

    pub(crate) fn set_host(self, host: Rc<DockHost>) {
        self.host.set_value(Some(host));
    }

    /// Returns the host of the area showing this dock.
    pub(crate) fn host(self) -> Option<Rc<DockHost>> {
        self.host.get_value()
    }

    /// Returns the tabs of group `id`.
    pub(crate) fn tabs_in(self, id: NodeId) -> Vec<PanelId> {
        self.arranged
            .with(|a| a.group(id).map(|g| g.tabs.clone()).unwrap_or_default())
    }

    /// Returns the group that `panel` is in, without tracking.
    pub(crate) fn group_id(self, panel: PanelId) -> Option<NodeId> {
        self.state
            .with_untracked(|s| s.group_of(panel).map(|(_, g)| g.id))
    }

    /// Returns true if group `id` holds the focused panel.
    pub(crate) fn group_focused(self, id: NodeId) -> bool {
        self.focused.get().is_some_and(|panel| {
            self.state
                .with(|s| s.group_of(panel).is_some_and(|(_, g)| g.id == id))
        })
    }

    /// Returns the center group that a panel added to the center joins.
    ///
    /// It is the center group that was last active.
    fn recent_center_group(self) -> Option<NodeId> {
        self.state.with_untracked(|s| {
            self.recent.with_untracked(|recent| {
                recent.iter().find_map(|p| match s.group_of(*p) {
                    Some((Region::Center, g)) => Some(g.id),
                    _ => None,
                })
            })
        })
    }

    /// Notes `panel` as the most recently active.
    fn remember(self, panel: PanelId) {
        if self.recent.with_untracked(|r| r.first() != Some(&panel)) {
            self.recent.update(|r| {
                r.retain(|p| *p != panel);
                r.insert(0, panel);
            });
        }
    }
}
