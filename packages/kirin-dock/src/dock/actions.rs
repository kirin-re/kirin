//! Adds, removes, shows and moves panels.

use zgui::prelude::*;

use crate::PanelId;
use crate::dock::Dock;
use crate::model::place::Place;
use crate::model::state::Landing;

impl Dock {
    /// Adds `panel` at `place` and makes it the shown tab of its group.
    ///
    /// A panel already here moves. It does not take the focus: [`Dock::activate`] does.
    pub fn add(self, panel: PanelId, place: Place) {
        let focused = self.recent_group();
        self.edit(|s| s.add(panel, place, focused));
    }

    /// Moves `panel` to `place` and activates it.
    pub fn move_to(self, panel: PanelId, place: Place) {
        self.add(panel, place);
        self.activate(panel);
    }

    /// Removes `panel` without asking the host, and returns true if it was in this dock.
    ///
    /// The room of an emptied group goes to its neighbours. If the panel had the focus, its group's
    /// next shown tab takes the focus.
    pub fn remove(self, panel: PanelId) -> bool {
        let group = self.group_id(panel);
        if !self.state.with_untracked(|s| s.contains(panel)) {
            return false;
        }
        self.edit(|s| s.remove(panel));
        self.recent.update(|r| r.retain(|p| *p != panel));
        if self.focused.get_untracked() == Some(panel) {
            // The neighbour now shown in its group, if the group is left.
            let next = self
                .state
                .with_untracked(|s| group.and_then(|id| s.group(id)).map(|g| g.active));
            self.focused.set(None);
            if let Some(next) = next {
                self.focus(next);
            }
        }
        true
    }

    /// Takes `panel` out of this dock so that it can be moved to another one, for example into a
    /// detached window.
    ///
    /// It does the same as [`Dock::remove`]. The panel's view is built again in the dock it is
    /// [inserted](Dock::insert) into.
    pub fn take(self, panel: PanelId) -> bool {
        self.remove(panel)
    }

    /// Adds a panel taken from another dock at `place`, and activates it.
    pub fn insert(self, panel: PanelId, place: Place) {
        self.move_to(panel, place);
    }

    /// Shows `panel`'s tab in its group and gives it the focus.
    pub fn activate(self, panel: PanelId) {
        self.show(panel, true);
    }

    /// Shows `panel` like [`Dock::activate`], but only tells the host when `notify` is true.
    ///
    /// Moving through the tab bar with the arrow keys passes false, so that focus stays on the bar.
    pub(crate) fn show(self, panel: PanelId, notify: bool) {
        let Some((id, shown)) = self
            .state
            .with_untracked(|s| s.group_of(panel).map(|g| (g.id, g.active == panel)))
        else {
            return;
        };
        if !shown {
            self.state.update(|s| {
                if let Some(group) = s.group_mut(id) {
                    group.active = panel;
                }
            });
        }
        self.focus(panel);
        if notify && let Some(host) = self.host() {
            (host.activated)(panel);
        }
    }

    /// Marks `panel` as focused, as clicking inside it does, and tells the host when this changes.
    ///
    /// It does not bring the panel to the front. [`Dock::activate`] does that.
    pub fn focus(self, panel: PanelId) {
        if !self.state.with_untracked(|s| s.contains(panel)) {
            return;
        }
        self.remember(panel);
        if self.focused.get_untracked() != Some(panel) {
            self.focused.set(Some(panel));
            if let Some(host) = self.host() {
                (host.focused)(panel);
            }
        }
    }

    /// Shows the next or previous tab of the focused group, wrapping around in bar order.
    ///
    /// Without a focused panel, it works on the first group.
    pub fn next_tab(self, forward: bool) {
        let Some(tabs) = self.current_group() else {
            return;
        };
        let (tabs, active) = tabs;
        let at = tabs.iter().position(|p| *p == active).unwrap_or(0) as isize;
        let step = if forward { 1 } else { -1 };
        let next = (at + step).rem_euclid(tabs.len() as isize) as usize;
        self.activate(tabs[next]);
    }

    /// Shows tab `n` of the focused group, counting from 1. Any `n` of 9 or more shows the last
    /// tab, as in browsers.
    pub fn tab(self, n: usize) {
        let Some((tabs, _)) = self.current_group() else {
            return;
        };
        let index = if n >= 9 {
            tabs.len().checked_sub(1)
        } else {
            n.checked_sub(1)
        };
        if let Some(panel) = index.and_then(|i| tabs.get(i)) {
            self.activate(*panel);
        }
    }

    /// Returns the tabs and the shown tab of the focused group.
    ///
    /// Without a focused group, it returns those of the first group.
    fn current_group(self) -> Option<(Vec<PanelId>, PanelId)> {
        let focused = self.focused.get_untracked();
        self.state.with_untracked(|s| {
            focused
                .and_then(|p| s.group_of(p))
                .or_else(|| s.groups().into_iter().next())
                .map(|g| (g.tabs.clone(), g.active))
        })
    }

    /// Takes in `panel` dropped at `(x, y)` from another dock, or returns false and adds nothing.
    ///
    /// The drop lands in the tabs or beside the group under the pointer, along an edge of the dock,
    /// or in an empty dock. The position is in CSS pixels of the window. When nothing takes the
    /// panel, the host places it by default.
    pub fn receive(self, panel: PanelId, x: f32, y: f32) -> bool {
        let Some(landing) = self.area().and_then(|area| area.aim_foreign(panel, x, y)) else {
            return false;
        };
        if !self.edit(|s| s.receive(panel, landing)) {
            return false;
        }
        self.activate(panel);
        true
    }

    /// Asks the host to close `panel`.
    pub(crate) fn request_close(self, panel: PanelId) {
        if let Some(host) = self.host() {
            (host.close)(panel);
        }
    }

    /// Asks the host to close every other tab of `panel`'s group.
    pub(crate) fn close_others(self, panel: PanelId) {
        for other in self.state.with_untracked(|s| {
            s.group_of(panel)
                .map(|g| g.tabs.clone())
                .unwrap_or_default()
        }) {
            if other != panel {
                self.request_close(other);
            }
        }
    }

    /// Moves `panel` to `index` among its group's tabs.
    pub(crate) fn reorder(self, panel: PanelId, index: usize) {
        self.state.update(|s| s.reorder(panel, index));
        self.activate(panel);
    }

    /// Carries out a drop of `panel`.
    pub(crate) fn land(self, panel: PanelId, landing: Landing) {
        if self.edit(|s| s.land(panel, landing)) {
            self.activate(panel);
        }
    }
}
