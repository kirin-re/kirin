//! Maps headless panel bindings to live GPUI panel handles.
use crate::panels::program::ProgramPanel;
use gpui_kit::*;
use kirin_application::{
    context::ProgramContext,
    navigation::{PanelId, Sources},
};
use std::collections::BTreeMap;

#[derive(Default)]
pub struct PanelHub {
    pub annotation_drafts: std::collections::BTreeSet<u64>,
    /// Program source → pane owning the current selection gesture. Not persisted.
    pub selection_owners: BTreeMap<PanelId, PanelId>,
    pub activity: BTreeMap<u64, String>,
    pub classifications: BTreeMap<String, crate::panels::program::classification::State>,
    pub expanded: BTreeMap<
        String,
        (
            kirin_application::program_view::ProgramView,
            std::sync::Arc<Vec<String>>,
        ),
    >,
    pub decoding: std::collections::BTreeSet<String>,
    pub analysis: BTreeMap<String, crate::panels::program::decode::State>,
    pub knowledge: crate::project::knowledge::Projects,
    pub sources: Sources,
    pub contexts: BTreeMap<PanelId, ProgramContext>,
    pub views: BTreeMap<PanelId, WeakEntity<ProgramPanel>>,
    /// Prototypes of functions decompiled this session, by image and start,
    /// for the listing's function headings. Not persisted.
    pub signatures: BTreeMap<(String, u64), String>,
    /// Analyses running (or failed) after import, by image.
    pub analyzing: BTreeMap<String, crate::project::analysis::Run>,
}
struct SharedHub(Entity<PanelHub>);
impl Global for SharedHub {}
pub fn init(cx: &mut App) {
    let hub = cx.new(|_| PanelHub::default());
    cx.set_global(SharedHub(hub));
}
pub fn hub(cx: &App) -> Entity<PanelHub> {
    cx.global::<SharedHub>().0.clone()
}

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

/// View state (including presentation changes) must be saved even when selection is unchanged.
pub fn notify_session(cx: &mut App) {
    hub(cx).update(cx, |_, cx| cx.notify());
}

/// A companion asks the workspace to reveal its originating program view.
pub struct RevealProgram {
    pub source: PanelId,
    pub address: u64,
}
impl EventEmitter<RevealProgram> for PanelHub {}

/// One replaceable activity per panel; panel release clears its entry.
pub fn activity(owner: u64, message: Option<String>, cx: &mut App) {
    hub(cx).update(cx, |hub, cx| {
        if set_activity(hub, owner, message) {
            cx.notify();
        }
    });
}
/// As `activity`, inside an update of the hub; returns whether it changed.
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
