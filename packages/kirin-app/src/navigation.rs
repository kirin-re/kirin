//! Navigation history of program panels and the bindings of dependent panels.
//!
//! Kirin keeps a navigation history for each program panel. The bindings here make dependent panels
//! follow a program view.

use kirin_core::{Location, Selection};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Layout in which a program panel shows code.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Presentation {
    /// Lists the code and data by address.
    Linear,
    /// Draws the function as a control-flow graph.
    Graph,
}

fn default_linear_scale() -> f32 {
    1.
}

/// Scroll and zoom state of a program panel in both presentations.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Viewport {
    /// Address of the first row shown in the linear listing.
    pub linear_top: u64,

    /// Horizontal scroll offset of the linear listing, in pixels.
    #[serde(default)]
    pub linear_left: f32,
    /// Zoom of the linear listing.
    #[serde(default = "default_linear_scale")]
    pub linear_scale: f32,
    /// Center of the graph view.
    pub graph_center: [f32; 2],
    /// Zoom of the graph view.
    pub graph_scale: f32,

    /// Entry address of the function that `graph_center` and `graph_scale` belong to.
    #[serde(default)]
    pub graph_function: Option<u64>,
}

/// Entry in the navigation history for a place that a panel showed, including how the panel showed
/// it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Visit {
    /// Location that the visit shows.
    pub location: Location,
    /// Selection in effect during the visit.
    pub selection: Selection,
    /// Presentation that the panel used during the visit.
    pub presentation: Presentation,
    /// Scroll and zoom state during the visit.
    pub viewport: Viewport,
}

/// Back and forward history of a program panel around its current visit.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Navigation {
    /// Visit that the panel shows.
    pub current: Visit,
    /// Earlier visits. The most recent one is last.
    back: Vec<Visit>,
    /// Visits to return to after `back`. The nearest one is last.
    forward: Vec<Visit>,
}

impl Navigation {
    /// Creates a history with a single linear visit that selects `location`.
    pub fn new(location: Location) -> Self {
        Self {
            current: Visit {
                selection: Selection::Object(location.clone()),
                viewport: Viewport {
                    linear_top: location.virtual_address,
                    linear_left: 0.,
                    linear_scale: 1.,
                    graph_center: [0., 0.],
                    graph_scale: 1.,
                    graph_function: None,
                },
                location,
                presentation: Presentation::Linear,
            },
            back: vec![],
            forward: vec![],
        }
    }

    /// Makes `destination` the current visit and clears the forward history.
    ///
    /// Does nothing if `destination` equals the current visit.
    pub fn navigate(&mut self, destination: Visit) {
        if destination == self.current {
            return;
        }
        self.back
            .push(std::mem::replace(&mut self.current, destination));
        self.forward.clear();
    }

    /// Moves to the previous visit.
    ///
    /// Returns `false` if there is no previous visit.
    pub fn back(&mut self) -> bool {
        let Some(previous) = self.back.pop() else {
            return false;
        };
        self.forward
            .push(std::mem::replace(&mut self.current, previous));
        true
    }

    /// Moves to the next visit.
    ///
    /// Returns `false` if there is no next visit.
    pub fn forward(&mut self) -> bool {
        let Some(next) = self.forward.pop() else {
            return false;
        };
        self.back.push(std::mem::replace(&mut self.current, next));
        true
    }

    /// Removes the back and forward visits for which `valid` returns false. The current visit is
    /// kept.
    ///
    /// A rebuilt program view calls this when it restores its navigation, so that visits to
    /// addresses that no longer exist are dropped.
    pub fn retain_history(&mut self, mut valid: impl FnMut(&Visit) -> bool) {
        self.back.retain(|visit| valid(visit));
        self.forward.retain(|visit| valid(visit));
    }

    /// Returns `true` if there is a previous visit.
    pub fn can_go_back(&self) -> bool {
        !self.back.is_empty()
    }

    /// Returns `true` if there is a next visit.
    pub fn can_go_forward(&self) -> bool {
        !self.forward.is_empty()
    }

    /// Returns a navigation starting at the current visit. Its back and forward history is empty.
    pub fn duplicate(&self) -> Self {
        Self {
            current: self.current.clone(),
            back: vec![],
            forward: vec![],
        }
    }

    /// Changes the selection of the current visit without adding a history entry.
    pub fn select(&mut self, selection: Selection) {
        self.current.selection = selection;
    }

    /// Scrolls the linear listing of the current visit without adding a history entry.
    pub fn scroll_linear(&mut self, top: u64) {
        self.current.viewport.linear_top = top;
    }

    /// Switches the current visit to `mode`.
    ///
    /// # Errors
    ///
    /// Returns an error if `mode` is [`Presentation::Graph`] and `function_available` is false.
    pub fn set_presentation(
        &mut self,
        mode: Presentation,
        function_available: bool,
    ) -> Result<(), &'static str> {
        if mode == Presentation::Graph && !function_available {
            return Err("No recognized function at this location");
        }
        self.current.presentation = mode;
        Ok(())
    }
}

/// Persisted ID of a panel. [`crate::identity`] allocates it.
pub type PanelId = u64;

/// Persisted ID of a workspace window.
pub type WindowId = u64;

/// Choice of the program view that a dependent panel (e.g. the decompiler) shows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Binding {
    /// Follows the program panel that was last active in the panel's window.
    FollowActive,

    /// Follows the active program panel of the window.
    ///
    /// Until the window has an active program panel, the panel with this ID is shown.
    /// [`crate::context::BoundContext::refresh`] turns this binding into `FollowActive`
    /// once the window has an active program panel with a registered context.
    FollowView(PanelId),

    /// Shows a fixed selection and does not follow any program panel.
    ///
    /// The UI labels this state "unlinked".
    Pinned {
        /// Selection shown while the binding is pinned.
        selection: Selection,
        /// Program revision the selection was taken from.
        revision: u64,
    },
}

/// Registry of program panels that also tracks the last active one in each window.
#[derive(Default, Clone, Debug, Serialize, Deserialize)]
pub struct Sources {
    /// Window of each program panel.
    pub programs: BTreeMap<PanelId, WindowId>,
    /// Program panel last activated in each window.
    pub last_active: BTreeMap<WindowId, PanelId>,
}

impl Sources {
    /// Records `panel` as the active program panel of its window.
    ///
    /// Does nothing if `panel` is not a registered program panel.
    pub fn activate_program(&mut self, panel: PanelId) {
        if let Some(window) = self.programs.get(&panel) {
            self.last_active.insert(*window, panel);
        }
    }

    /// Returns the program panel that `binding` follows in `window`.
    ///
    /// # Returns
    ///
    /// Returns `None` for a pinned binding, and when the resolved panel is not a program
    /// panel in `window`.
    pub fn resolve(&self, binding: &Binding, window: WindowId) -> Option<PanelId> {
        let id = match binding {
            Binding::FollowActive => *self.last_active.get(&window)?,
            // While a restored layout registers its program panels, no panel may be active
            // yet, so the named panel is used. BoundContext::refresh replaces the binding
            // once the active panel has a context.
            Binding::FollowView(id) => self.last_active.get(&window).copied().unwrap_or(*id),
            Binding::Pinned { .. } => return None,
        };
        (self.programs.get(&id) == Some(&window)).then_some(id)
    }

    /// Unregisters a closed program panel.
    pub fn close(&mut self, panel: PanelId) {
        self.programs.remove(&panel);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn location(address: u64) -> Location {
        Location {
            image: "sample".into(),
            address_space: "ram".into(),
            virtual_address: address,
        }
    }

    #[test]
    fn reference_history_restores_graph_and_viewport_and_branches() {
        let mut nav = Navigation::new(location(0x1000));
        nav.set_presentation(Presentation::Graph, true).unwrap();
        nav.current.viewport.graph_scale = 2.;
        nav.current.viewport.linear_left = 460.;
        nav.current.viewport.linear_scale = 1.44;
        let original = nav.current.clone();
        nav.navigate(Navigation::new(location(0x2000)).current);
        nav.scroll_linear(0x2100);
        assert!(nav.back());
        assert_eq!(nav.current, original);
        nav.navigate(Navigation::new(location(0x3000)).current);
        assert!(!nav.forward());
        assert!(!nav.duplicate().back());
    }

    #[test]
    fn viewport_zoom_survives_session_roundtrip_and_defaults_for_old_sessions() {
        let mut nav = Navigation::new(location(0x1000));
        nav.current.viewport.linear_scale = 1.44;
        let encoded = serde_json::to_string(&nav).unwrap();
        let restored: Navigation = serde_json::from_str(&encoded).unwrap();
        assert_eq!(restored, nav);
        let mut old = serde_json::to_value(nav.current.viewport).unwrap();
        old.as_object_mut().unwrap().remove("linear_scale");
        let restored: Viewport = serde_json::from_value(old).unwrap();
        assert_eq!(restored.linear_scale, 1.);
    }

    #[test]
    fn scrolling_and_selection_do_not_add_visits() {
        let mut nav = Navigation::new(location(0x1000));
        nav.scroll_linear(0x5000);
        assert_eq!(nav.current.location.virtual_address, 0x1000);
        nav.select(Selection::Object(location(0x1010)));
        assert!(!nav.back());
        assert!(nav.set_presentation(Presentation::Graph, false).is_err());
    }

    #[test]
    fn linked_panels_follow_the_active_program_in_their_window() {
        let mut sources = Sources::default();
        sources.programs.insert(1, 10);
        sources.programs.insert(2, 10);
        sources.activate_program(1);
        let binding = Binding::FollowView(1);
        assert_eq!(sources.resolve(&binding, 10), Some(1));
        sources.activate_program(2);
        assert_eq!(sources.resolve(&binding, 10), Some(2));
        assert_eq!(sources.resolve(&Binding::FollowActive, 10), Some(2));
        assert_eq!(sources.resolve(&Binding::FollowActive, 20), None);
        sources.close(2);
        assert_eq!(sources.resolve(&binding, 10), None);
    }
}
