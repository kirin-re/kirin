//! Hub of program views, projects, and analysis progress that windows share.
//!
//! Each part is its own signal, so a panel updates only when something that it reads changes.

pub mod projects;

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

use kirin_app::context::ProgramContext;
use kirin_app::navigation::{PanelId, Sources};
use kirin_app::pcode::Pcode;
use kirin_app::program_view::ProgramView;
use kirin_core::note::Note;
use zgui::prelude::*;

pub use self::projects::{Projects, State as Project, Status as ProjectStatus};
use crate::state::App;
use crate::state::reactive::Channel;
use crate::widgets::notifications::NotificationCenter;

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
    pub notes: Arc<Vec<Note>>,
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

/// Per-image raw P-code cache entries keyed by `(program_revision, pcode)`.
pub type PcodeCache = BTreeMap<String, (u64, Arc<Pcode>)>;

/// Request from a program view for P-code lifting on `image`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PcodeDemand {
    pub image: String,
    pub source: Option<PathBuf>,
    /// Instruction byte ranges visible in the view, cursor target first.
    pub ranges: Vec<Range<u64>>,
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
    /// Latest baseline for each image, once background work has replaced the initially opened
    /// program.
    pub baselines: RwSignal<BTreeMap<String, Baseline>, LocalStorage>,
    /// Images whose background decoding is running.
    pub decoding: RwSignal<BTreeSet<String>, LocalStorage>,
    /// Lifted raw P-code per image as `(program_revision, pcode)`.
    pub pcode: RwSignal<PcodeCache, LocalStorage>,
    /// Views currently requesting P-code lifting, keyed by program view ID.
    pub pcode_wanted: RwSignal<BTreeMap<PanelId, PcodeDemand>, LocalStorage>,
    /// Images whose background P-code lifting is running.
    pub pcode_decoding: RwSignal<BTreeSet<String>, LocalStorage>,
    /// Latest P-code lifting error per image, cleared on success or when P-code is turned off.
    pub pcode_error: RwSignal<BTreeMap<String, String>, LocalStorage>,
    /// Monotonic retry counter per image so user-triggered retries clear failed ranges.
    pub pcode_retry: RwSignal<BTreeMap<String, u64>, LocalStorage>,
    /// Prototypes of the functions decompiled in this session, keyed by image and start address.
    ///
    /// Function headings in the listing show them. The prototypes are not saved.
    pub signatures: RwSignal<BTreeMap<(String, u64), String>, LocalStorage>,
    /// Decompiler panels currently decompiling or saving an edit. Background decoding pauses
    /// while this set is non-empty.
    pub decompiler_busy: RwSignal<BTreeSet<u64>, LocalStorage>,
    notifications: NotificationCenter,
    /// Decompiler panels with an unsaved edit. Program views cannot close while any are listed.
    pub annotation_drafts: RwSignal<BTreeSet<u64>, LocalStorage>,
    /// Panel that owns the current selection gesture, keyed by program source. The map is not
    /// persisted.
    pub selection_owners: StoredValue<BTreeMap<PanelId, PanelId>, LocalStorage>,
    pub reveal: Channel<Reveal>,
    pub views_closed: Channel<ViewsClosed>,
}

impl Hub {
    pub fn new(notifications: NotificationCenter) -> Self {
        Self {
            sources: RwSignal::new_local(Sources::default()),
            contexts: RwSignal::new_local(BTreeMap::new()),
            projects: RwSignal::new_local(Projects::default()),
            baselines: RwSignal::new_local(BTreeMap::new()),
            decoding: RwSignal::new_local(BTreeSet::new()),
            pcode: RwSignal::new_local(BTreeMap::new()),
            pcode_wanted: RwSignal::new_local(BTreeMap::new()),
            pcode_decoding: RwSignal::new_local(BTreeSet::new()),
            pcode_error: RwSignal::new_local(BTreeMap::new()),
            pcode_retry: RwSignal::new_local(BTreeMap::new()),
            signatures: RwSignal::new_local(BTreeMap::new()),
            decompiler_busy: RwSignal::new_local(BTreeSet::new()),
            notifications,
            annotation_drafts: RwSignal::new_local(BTreeSet::new()),
            selection_owners: StoredValue::new_local(BTreeMap::new()),
            reveal: Channel::new(),
            views_closed: Channel::new(),
        }
    }

    /// Sets or clears an indeterminate progress message for `owner`. Writes nothing if unchanged.
    pub fn set_progress(self, owner: u64, message: Option<String>) {
        match message {
            Some(message) => {
                self.update_decompiler_busy(owner, true);
                self.notifications
                    .set_progress(owner, None, None, message, None, Vec::new());
            }
            None => {
                self.update_decompiler_busy(owner, false);
                self.notifications.clear(owner);
            }
        }
    }

    fn update_decompiler_busy(self, owner: u64, busy: bool) {
        let is_decompiler = App::current()
            .is_some_and(|app| app.panels.kind(owner) == Some(crate::panels::decompiler::KIND));
        if !is_decompiler {
            return;
        }
        let present = self
            .decompiler_busy
            .with_untracked(|set| set.contains(&owner));
        if busy && !present {
            self.decompiler_busy.update(|set| {
                set.insert(owner);
            });
        } else if !busy && present {
            self.decompiler_busy.update(|set| {
                set.remove(&owner);
            });
        }
    }

    /// Returns the knowledge of the project that contains `image`.
    pub fn knowledge(self, program_id: &str) -> Option<Arc<kirin_app::knowledge::Knowledge>> {
        self.projects
            .with(|p| p.get(program_id).and_then(|s| s.document.clone()))
    }

    /// Returns the cached raw P-code for `image` if its program revision matches.
    pub fn pcode_for(self, program_id: &str, program_rev: u64) -> Option<Arc<Pcode>> {
        self.pcode.with(|map| {
            let (rev, pcode) = map.get(program_id)?;
            (*rev == program_rev).then(|| Arc::clone(pcode))
        })
    }

    /// Returns the cached raw P-code for `image` without subscribing to reactive updates.
    pub fn pcode_for_untracked(self, program_id: &str, program_rev: u64) -> Option<Arc<Pcode>> {
        self.pcode.with_untracked(|map| {
            let (rev, pcode) = map.get(program_id)?;
            (*rev == program_rev).then(|| Arc::clone(pcode))
        })
    }

    /// Clears any recorded P-code error for `image` and schedules a fresh lifting attempt.
    pub fn retry_pcode(self, program_id: &str) {
        let _ = self.pcode_error.try_update(|map| {
            map.remove(program_id);
        });
        let _ = self.pcode_retry.try_update(|map| {
            let count = map.entry(program_id.to_owned()).or_insert(0);
            *count = count.wrapping_add(1);
        });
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
            .with(|c| c.get(&panel).map(|context| context.program.id.clone()))
    }

    /// Returns the same result as [`Self::image_of`] without tracking.
    pub fn image_of_untracked(self, panel: PanelId) -> Option<String> {
        self.contexts
            .with_untracked(|c| c.get(&panel).map(|context| context.program.id.clone()))
    }

    /// Returns the main window that owns `panel`.
    pub fn window_of(self, panel: PanelId) -> Option<WindowKey> {
        self.sources.with(|s| s.programs.get(&panel).copied())
    }
}
