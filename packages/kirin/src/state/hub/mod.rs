//! Hub of program views, projects, and analysis progress that windows share.
//!
//! The hub contains the program views, projects, and analysis progress that every window and panel
//! uses.
//!
//! Each part is its own signal, so a panel updates only when something that it reads changes.

pub mod projects;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use kirin_app::context::ProgramContext;
use kirin_app::navigation::{PanelId, Sources};
use kirin_app::program_view::ProgramView;
use zgui::prelude::*;

pub use self::projects::{Projects, State as Project, Status as ProjectStatus};
use crate::state::reactive::Channel;

/// Key of a main window. Its program views and projects are keyed by it.
///
/// A detached window uses the key of its main window.
pub type WindowKey = u64;

/// Latest baseline of a program.
///
/// Background analysis and classification publish new views of the program here, and every view of
/// that image picks them up.
#[derive(Clone)]
pub struct Baseline {
    pub view: ProgramView,
    pub notes: Arc<Vec<String>>,
}

/// Request for the program view `source` to show `address` in the window that contains it.
#[derive(Clone, Debug)]
pub struct Reveal {
    pub source: PanelId,
    pub address: u64,
}

/// Event sent when the program views of `window` close together.
///
/// Projects left without views can then close.
#[derive(Clone, Debug)]
pub struct ViewsClosed {
    pub window: WindowKey,
}

/// Shared program and project state.
///
/// Its getters are tracked, so a component that calls one updates when the value changes.
#[derive(Copy, Clone)]
pub struct Hub {
    /// Program view that each panel follows, plus the active program view of each window.
    pub sources: RwSignal<Sources, LocalStorage>,
    /// Program and selection of each program view, published for the panels that follow it.
    pub contexts: RwSignal<BTreeMap<PanelId, ProgramContext>, LocalStorage>,
    /// Open projects.
    pub projects: RwSignal<Projects, LocalStorage>,
    /// Latest baseline of each image, once background work replaced the program with which it was
    /// opened.
    pub baselines: RwSignal<BTreeMap<String, Baseline>, LocalStorage>,
    /// Images whose background decoding is running.
    pub decoding: RwSignal<BTreeSet<String>, LocalStorage>,
    /// Prototypes of the functions decompiled in this session, keyed by image and start address.
    ///
    /// Function headings in the listing show them. The prototypes are not saved.
    pub signatures: RwSignal<BTreeMap<(String, u64), String>, LocalStorage>,
    /// Activity message of each owner (e.g. a panel or a task) for the status bar. An owner
    /// has at most one message.
    pub activity: RwSignal<BTreeMap<u64, String>, LocalStorage>,
    /// Decompiler panels with an unsaved edit. Program views cannot close while any are listed.
    pub annotation_drafts: RwSignal<BTreeSet<u64>, LocalStorage>,
    /// Panel that owns the current selection gesture, keyed by program source. The map is not
    /// persisted.
    pub selection_owners: StoredValue<BTreeMap<PanelId, PanelId>, LocalStorage>,
    pub reveal: Channel<Reveal>,
    pub views_closed: Channel<ViewsClosed>,
}

impl Hub {
    pub fn new() -> Self {
        Self {
            sources: RwSignal::new_local(Sources::default()),
            contexts: RwSignal::new_local(BTreeMap::new()),
            projects: RwSignal::new_local(Projects::default()),
            baselines: RwSignal::new_local(BTreeMap::new()),
            decoding: RwSignal::new_local(BTreeSet::new()),
            signatures: RwSignal::new_local(BTreeMap::new()),
            activity: RwSignal::new_local(BTreeMap::new()),
            annotation_drafts: RwSignal::new_local(BTreeSet::new()),
            selection_owners: StoredValue::new_local(BTreeMap::new()),
            reveal: Channel::new(),
            views_closed: Channel::new(),
        }
    }

    /// Sets or clears the activity message of `owner`. Writes nothing if it is unchanged.
    pub fn set_activity(self, owner: u64, message: Option<String>) {
        let unchanged = self
            .activity
            .with_untracked(|a| a.get(&owner) == message.as_ref());
        if unchanged {
            return;
        }
        self.activity.update(|a| match message {
            Some(message) => {
                a.insert(owner, message);
            }
            None => {
                a.remove(&owner);
            }
        });
    }

    /// Returns the knowledge of the project that contains `image`.
    pub fn knowledge(self, image: &str) -> Option<Arc<kirin_app::knowledge::Knowledge>> {
        self.projects
            .with(|p| p.get(image).and_then(|s| s.document.clone()))
    }

    /// Returns the program view that `window` used last.
    pub fn active_panel(self, window: WindowKey) -> Option<PanelId> {
        self.sources.with(|s| s.last_active.get(&window).copied())
    }

    /// Returns the program, address, and selection shown by the program view that `window` used
    /// last.
    pub fn active_context(self, window: WindowKey) -> Option<kirin_app::context::ProgramContext> {
        let panel = self.active_panel(window)?;
        self.contexts.with(|c| c.get(&panel).cloned())
    }

    /// Returns the image that program view `panel` shows.
    pub fn image_of(self, panel: PanelId) -> Option<String> {
        self.contexts
            .with(|c| c.get(&panel).map(|context| context.program.image.clone()))
    }

    /// Returns the same result as [`Self::image_of`] without tracking.
    pub fn image_of_untracked(self, panel: PanelId) -> Option<String> {
        self.contexts
            .with_untracked(|c| c.get(&panel).map(|context| context.program.image.clone()))
    }

    /// Returns the main window to which `panel` belongs.
    pub fn window_of(self, panel: PanelId) -> Option<WindowKey> {
        self.sources.with(|s| s.programs.get(&panel).copied())
    }
}

impl Default for Hub {
    fn default() -> Self {
        Self::new()
    }
}
