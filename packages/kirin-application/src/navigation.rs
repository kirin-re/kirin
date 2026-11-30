use kirin_domain::{Location, Selection};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Presentation {
    Linear,
    Graph,
}

fn default_linear_scale() -> f32 {
    1.
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Viewport {
    pub linear_top: u64,
    #[serde(default)]
    pub linear_left: f32,
    #[serde(default = "default_linear_scale")]
    pub linear_scale: f32,
    pub graph_center: [f32; 2],
    pub graph_scale: f32,
    #[serde(default)]
    pub graph_function: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Visit {
    pub location: Location,
    pub selection: Selection,
    pub presentation: Presentation,
    pub viewport: Viewport,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Navigation {
    pub current: Visit,
    back: Vec<Visit>,
    forward: Vec<Visit>,
}

impl Navigation {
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
    pub fn navigate(&mut self, destination: Visit) {
        if destination == self.current {
            return;
        }
        self.back
            .push(std::mem::replace(&mut self.current, destination));
        self.forward.clear();
    }
    pub fn back(&mut self) -> bool {
        let Some(previous) = self.back.pop() else {
            return false;
        };
        self.forward
            .push(std::mem::replace(&mut self.current, previous));
        true
    }
    pub fn forward(&mut self) -> bool {
        let Some(next) = self.forward.pop() else {
            return false;
        };
        self.back.push(std::mem::replace(&mut self.current, next));
        true
    }
    /// Drop destinations removed by a memory-layout edit without creating visits.
    pub fn retain_history(&mut self, mut valid: impl FnMut(&Visit) -> bool) {
        self.back.retain(|visit| valid(visit));
        self.forward.retain(|visit| valid(visit));
    }
    pub fn can_go_back(&self) -> bool {
        !self.back.is_empty()
    }
    pub fn can_go_forward(&self) -> bool {
        !self.forward.is_empty()
    }
    pub fn duplicate(&self) -> Self {
        Self {
            current: self.current.clone(),
            back: vec![],
            forward: vec![],
        }
    }
    pub fn select(&mut self, selection: Selection) {
        self.current.selection = selection;
    }
    pub fn scroll_linear(&mut self, top: u64) {
        self.current.viewport.linear_top = top;
    }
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

pub type PanelId = u64;
pub type WindowId = u64;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Binding {
    FollowActive,
    /// Legacy session spelling. Linked panels now follow the active program.
    FollowView(PanelId),
    /// Serialized spelling retained for unlinked selection snapshots.
    Pinned {
        selection: Selection,
        revision: u64,
    },
}

#[derive(Default, Clone, Debug, Serialize, Deserialize)]
pub struct Sources {
    pub programs: BTreeMap<PanelId, WindowId>,
    pub last_active: BTreeMap<WindowId, PanelId>,
}
impl Sources {
    pub fn activate_program(&mut self, panel: PanelId) {
        if let Some(window) = self.programs.get(&panel) {
            self.last_active.insert(*window, panel);
        }
    }
    pub fn resolve(&self, binding: &Binding, window: WindowId) -> Option<PanelId> {
        let id = match binding {
            Binding::FollowActive => *self.last_active.get(&window)?,
            // Preserve an old layout's source while registration is incomplete.
            // BoundContext canonicalizes this once the active context is ready.
            Binding::FollowView(id) => self.last_active.get(&window).copied().unwrap_or(*id),
            Binding::Pinned { .. } => return None,
        };
        (self.programs.get(&id) == Some(&window)).then_some(id)
    }
    pub fn transfer(&mut self, panel: PanelId, destination: WindowId) {
        if let Some(source) = self.programs.insert(panel, destination)
            && self.last_active.get(&source) == Some(&panel)
        {
            self.last_active.remove(&source);
        }
        self.last_active.insert(destination, panel);
    }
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
        sources.transfer(1, 20);
        assert_eq!(sources.resolve(&binding, 10), Some(2));
        assert_eq!(sources.resolve(&Binding::FollowActive, 20), Some(1));
        sources.close(2);
        assert_eq!(sources.resolve(&binding, 10), None);
    }
}
