//! Saves the layout and restores a saved one.

use zgui::prelude::*;

use crate::dock::Dock;
use crate::model::adapt::Adapt;
use crate::model::state::DockState;

impl Dock {
    /// Returns the current layout.
    ///
    /// An effect that reads it runs again on every change, which is exactly when a session needs
    /// saving.
    pub fn save(self) -> DockState {
        self.state.get()
    }

    /// Shows `state` instead, once it is checked.
    ///
    /// A focused panel that the state lacks loses the focus.
    ///
    /// # Errors
    ///
    /// Returns the reason the state is invalid. Nothing changes in that case.
    pub fn load(self, state: DockState) -> Result<(), String> {
        state.validate()?;
        let focused = self.focused.get_untracked();
        if focused.is_some_and(|p| !state.contains(p)) {
            self.focused.set(None);
        }
        self.recent.update(|r| r.retain(|p| state.contains(*p)));
        self.state.set(state);
        Ok(())
    }

    /// Shows `default` the same way [`Dock::load`] does.
    ///
    /// It also forgets which side docks were collapsed automatically, so the docks that are open in
    /// `default` stay open until the window gets narrower.
    ///
    /// # Errors
    ///
    /// Returns the reason if `default` is invalid. Nothing changes in that case.
    pub fn reset(self, default: DockState) -> Result<(), String> {
        self.load(default)?;
        self.adapt.set_value(Adapt::default());
        Ok(())
    }
}
