//! The dock's state, held in signals, and all the ways the host and the views change it.

mod actions;
mod persist;

use std::rc::Rc;

use zgui::prelude::*;

use crate::PanelId;
use crate::host::DockHost;
use crate::model::geometry::{Arranged, arrange};
use crate::model::state::DockState;
use crate::model::tree::{Node, NodeId};

/// A set of tab groups in nested splits.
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
    /// Size in CSS pixels of the area showing this dock, which the layout is fitted to.
    size: RwSignal<(f64, f64), LocalStorage>,
    /// The layout as rectangles, worked out once per change for every view that reads it.
    pub(crate) arranged: Memo<Arranged>,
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
        let size = RwSignal::new_local(state.size);
        let state = RwSignal::new_local(state);
        Self {
            state,
            focused: RwSignal::new_local(None),
            recent: RwSignal::new_local(Vec::new()),
            size,
            arranged: Memo::new(move |_| state.with(|s| arrange(s, size.get()))),
            host: StoredValue::new_local(None),
            area: StoredValue::new_local(None),
        }
    }

    /// Returns the focused panel, which is the panel last clicked in, chosen or activated.
    pub fn focused(self) -> Option<PanelId> {
        self.focused.get()
    }

    /// Returns every panel in layout order.
    pub fn panels(self) -> Vec<PanelId> {
        self.state.with(DockState::panels)
    }

    /// Returns true if `panel` is in this dock.
    pub fn contains(self, panel: PanelId) -> bool {
        self.state.with(|s| s.contains(panel))
    }

    /// Returns the tabs of the group that `panel` is in, in tab bar order.
    ///
    /// The result is empty if `panel` is not in this dock.
    pub fn group_of(self, panel: PanelId) -> Vec<PanelId> {
        self.state.with(|s| {
            s.group_of(panel)
                .map(|g| g.tabs.clone())
                .unwrap_or_default()
        })
    }

    /// Returns true if `panel` is the tab its group shows.
    pub fn is_shown(self, panel: PanelId) -> bool {
        self.state
            .with(|s| s.group_of(panel).is_some_and(|g| g.active == panel))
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
            .with_untracked(|s| s.group_of(panel).map(|g| g.id))
    }

    /// Returns true if group `id` holds the focused panel.
    pub(crate) fn group_focused(self, id: NodeId) -> bool {
        self.focused.get().is_some_and(|panel| {
            self.state
                .with(|s| s.group_of(panel).is_some_and(|g| g.id == id))
        })
    }

    /// Returns the group of the panel that was active last, which [`Place::Focused`] joins.
    ///
    /// [`Place::Focused`]: crate::Place::Focused
    fn recent_group(self) -> Option<NodeId> {
        self.state.with_untracked(|s| {
            self.recent
                .with_untracked(|recent| recent.iter().find_map(|p| s.group_of(*p).map(|g| g.id)))
        })
    }

    /// Sets the size of the area showing this dock, which the layout is fitted to.
    pub(crate) fn set_size(self, size: (f64, f64)) {
        if self.size.get_untracked() != size {
            self.size.set(size);
        }
    }

    /// Changes the layout with `change`, after fitting its lengths to the size it is shown at.
    ///
    /// The fitted lengths are the ones on screen, so a change measures what the user sees.
    fn edit<R>(self, change: impl FnOnce(&mut DockState) -> R) -> R {
        let size = self.size.get_untracked();
        let mut next = self.state.get_untracked();
        next.fit(size);
        let out = change(&mut next);
        if self.state.with_untracked(|s| *s != next) {
            self.state.set(next);
        }
        out
    }

    /// Returns the on-screen lengths of the children of split `id` and the smallest length each
    /// can take, in CSS pixels along the split.
    ///
    /// It first fits the stored layout to the dock's size, so that the stored lengths are the
    /// on-screen ones that a divider drag starts from.
    pub(crate) fn lengths(self, id: NodeId) -> Option<(Vec<f64>, Vec<f64>)> {
        self.edit(|s| match s.split(id)? {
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

    /// Gives the children of split `id` new lengths.
    pub(crate) fn resize(self, id: NodeId, lengths: Vec<f64>) {
        self.edit(|s| s.resize(id, lengths));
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
