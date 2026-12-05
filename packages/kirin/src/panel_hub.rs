//! Maps headless panel bindings to live GPUI panel handles.

use crate::panels::program::ProgramPanel;
use gpui_kit::*;
use kirin_app::{
    context::ProgramContext,
    navigation::{PanelId, Sources},
};
use std::collections::BTreeMap;

/// Live state shared by the panels of every window.
#[derive(Default)]
pub struct PanelHub {
    pub annotation_drafts: std::collections::BTreeSet<u64>,

    /// Maps each program source to the pane that owns the current selection gesture.
    ///
    /// Not persisted.
    pub selection_owners: BTreeMap<PanelId, PanelId>,
    pub activity: BTreeMap<u64, String>,
    pub classifications: BTreeMap<String, crate::panels::program::classification::State>,
    pub expanded: BTreeMap<
        String,
        (
            kirin_app::program_view::ProgramView,
            std::sync::Arc<Vec<String>>,
        ),
    >,
    pub decoding: std::collections::BTreeSet<String>,
    pub analysis: BTreeMap<String, crate::panels::program::decode::State>,
    pub knowledge: crate::project::knowledge::Projects,
    pub sources: Sources,
    pub contexts: BTreeMap<PanelId, ProgramContext>,
    pub views: BTreeMap<PanelId, WeakEntity<ProgramPanel>>,

    /// Prototypes of functions decompiled this session, keyed by image and start address.
    ///
    /// The listing shows them in function headings. Not persisted.
    pub signatures: BTreeMap<(String, u64), String>,

    /// Post-import analysis runs keyed by image, including runs that failed.
    pub analyzing: BTreeMap<String, crate::project::analysis::Run>,
}
struct SharedHub(Entity<PanelHub>);
impl Global for SharedHub {}

/// Creates the shared hub and installs it as application state.
pub fn init(cx: &mut App) {
    let hub = cx.new(|_| PanelHub::default());
    cx.set_global(SharedHub(hub));
}

/// Returns the shared hub.
pub fn hub(cx: &App) -> Entity<PanelHub> {
    cx.global::<SharedHub>().0.clone()
}

/// Returns `true` if no decompiler annotation edit is pending.
///
/// Otherwise shows a warning toast asking the user to save or cancel the edit first.
pub fn allow_discarding_views(window: &mut Window, cx: &mut App) -> bool {
    if hub(cx).read(cx).annotation_drafts.is_empty() {
        return true;
    }
    crate::widgets::alerts::toast(
        window,
        crate::widgets::alerts::Tone::Warning,
        "Save or cancel the decompiler edit first.",
        cx,
    );
    false
}

/// Notifies hub observers so that each workspace saves its session.
///
/// View state, including presentation changes, must be saved even when the selection is
/// unchanged.
pub fn notify_session(cx: &mut App) {
    hub(cx).update(cx, |_, cx| cx.notify());
}

/// Event asking the workspace to reveal the program view that a companion panel follows.
pub struct RevealProgram {
    pub source: PanelId,
    pub address: u64,
}
impl EventEmitter<RevealProgram> for PanelHub {}

/// Sets or clears the activity message shown for a panel.
///
/// Each panel has at most one activity, and a new message replaces the old message.
/// Panels clear their entry when they are released.
pub fn activity(owner: u64, message: Option<String>, cx: &mut App) {
    hub(cx).update(cx, |hub, cx| {
        if set_activity(hub, owner, message) {
            cx.notify();
        }
    });
}

/// Sets or clears a panel activity from inside an existing hub update.
///
/// Returns `true` if the stored activity changed.
pub fn set_activity(hub: &mut PanelHub, owner: u64, message: Option<String>) -> bool {
    if hub.activity.get(&owner) == message.as_ref() {
        return false;
    }
    if let Some(message) = message {
        hub.activity.insert(owner, message);
    } else {
        hub.activity.remove(&owner);
    }
    true
}
