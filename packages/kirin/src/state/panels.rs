//! Models of the open panels.
//!
//! The view of a panel is rebuilt every time it is mounted, which happens when its tab moves to
//! another group, when the panel is detached, or when a layout is restored. Anything that a panel
//! needs to keep is therefore stored in its model. This module creates each model under its own
//! reactive owner and disposes of it when the panel closes.

use std::any::Any;
use std::collections::HashMap;
use std::rc::Rc;

use kirin_app::navigation::PanelId;
use zgui::prelude::*;
use zgui::reactive::{Mounted, Scope};

use crate::state::owner::Owner;

/// Name of a panel kind used by the dock and session files.
pub type PanelKind = &'static str;

/// Specification of how the workspace shows and saves panels of one kind.
///
/// Each screen module registers its kinds with [`Panels::register_kind`].
#[derive(Clone)]
pub struct KindSpec {
    /// Function that returns the tab title.
    pub title: Rc<dyn Fn(PanelId) -> String>,
    /// Function that returns the tab tooltip.
    pub tooltip: Rc<dyn Fn(PanelId) -> Option<String>>,
    /// Function that builds the view of the panel. It is called on every mount, so the view must
    /// not keep any state.
    pub view: Rc<dyn Fn(PanelId) -> AnyView>,
    /// Extra items for the ⋯ menu of the panel.
    pub menu: Option<Rc<dyn Fn(PanelId) -> AnyView>>,
    /// Function that returns the state to save for the session, or `None` if the panel is not
    /// restored.
    pub save: Rc<dyn Fn(PanelId) -> Option<serde_json::Value>>,
    /// Function that creates the model of panel `id` from saved state and inserts it into
    /// [`Panels`].
    pub restore: Rc<dyn Fn(PanelId, serde_json::Value) -> Result<(), String>>,
    /// Callback called when the panel is added to a window or moved to another one.
    pub placed: Option<Rc<dyn Fn(PanelId, crate::state::hub::WindowKey)>>,
    /// Place where `crate::workspace::dock::shell::show_or_open` opens a new panel of this kind.
    pub placement: Placement,
    /// Whether panels of this kind require an open project (stashed while on the welcome screen).
    pub requires_open_project: bool,
}

/// Place where a new panel opens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Placement {
    /// In the dock of the main window, beside the panels of the same kind.
    Docked,
    /// In a new detached window of the main window, with the given width and height.
    Detached(f32, f32),
}

struct Entry {
    kind: PanelKind,
    model: Rc<dyn Any>,
    scope: Mounted,
}

/// Registry of panel kinds and open panels.
///
/// Its getters are tracked, so callers update when panels open or close.
#[derive(Copy, Clone)]
pub struct Panels {
    scope: StoredValue<Rc<Scope>, LocalStorage>,
    entries: StoredValue<HashMap<PanelId, Entry>, LocalStorage>,
    /// Every open panel and its kind.
    open: RwSignal<Vec<(PanelId, PanelKind)>, LocalStorage>,
    kinds: StoredValue<HashMap<PanelKind, (Owner, KindSpec)>, LocalStorage>,
    kinds_version: RwSignal<u64, LocalStorage>,
}

impl Panels {
    /// Creates a store whose models belong to the current owner.
    ///
    /// Create it above every window.
    pub fn new() -> Self {
        Self {
            scope: StoredValue::new_local(Rc::new(Scope::new())),
            entries: StoredValue::new_local(HashMap::new()),
            open: RwSignal::new_local(Vec::new()),
            kinds: StoredValue::new_local(HashMap::new()),
            kinds_version: RwSignal::new_local(0),
        }
    }

    /// Registers how Kirin built-in panels of `kind` are shown and saved.
    pub fn register_kind(self, kind: PanelKind, spec: KindSpec) {
        self.register_kind_owned(Owner::Kirin, kind, spec);
    }

    /// Registers how panels of `kind` owned by `owner` are shown and saved, replacing any earlier
    /// specification.
    pub fn register_kind_owned(self, owner: Owner, kind: PanelKind, spec: KindSpec) {
        self.kinds.update_value(|k| {
            k.insert(kind, (owner, spec));
        });
        self.kinds_version.update(|v| *v = v.wrapping_add(1));
    }

    /// Removes every panel kind registered under `owner` (RFC 0002, RFC 0010).
    ///
    /// Open panels whose kind is removed stay in the dock as placeholders keeping their state.
    pub fn remove_owner(self, owner: &Owner) -> usize {
        let mut removed = 0;
        self.kinds.update_value(|k| {
            let before = k.len();
            k.retain(|_, (entry_owner, _)| entry_owner != owner);
            removed = before - k.len();
        });
        if removed > 0 {
            self.kinds_version.update(|v| *v = v.wrapping_add(1));
        }
        removed
    }

    /// Returns the specification of panels of `kind`, tracking kind registrations.
    pub fn spec(self, kind: &str) -> Option<KindSpec> {
        let _ = self.kinds_version.get();
        self.spec_untracked(kind)
    }

    /// Returns the specification of panels of `kind` without subscribing to `kinds_version`.
    pub fn spec_untracked(self, kind: &str) -> Option<KindSpec> {
        self.kinds
            .with_value(|k| k.get(kind).map(|(_, spec)| spec.clone()))
    }

    /// Returns the specification for panel `id`'s kind.
    pub fn spec_of(self, id: PanelId) -> Option<KindSpec> {
        self.spec(self.kind(id)?)
    }

    /// Creates the model of panel `id` with `build` under the reactive owner of the panel.
    ///
    /// Replaces the model of a panel that already has one.
    pub fn insert<M: Clone + 'static>(
        self,
        id: PanelId,
        kind: PanelKind,
        build: impl FnOnce() -> M,
    ) -> M {
        self.remove(id);
        let scope = self.scope.with_value(|s| s.mount());
        let model = scope.with(build);
        let entry = Entry {
            kind,
            model: Rc::new(model.clone()),
            scope,
        };
        self.entries.update_value(|e| {
            e.insert(id, entry);
        });
        self.open.update(|o| o.push((id, kind)));
        model
    }

    /// Returns the model of panel `id` if it exists and is an `M`.
    pub fn get<M: Clone + 'static>(self, id: PanelId) -> Option<M> {
        self.entries
            .try_with_value(|e| e.get(&id)?.model.downcast_ref::<M>().cloned())
            .flatten()
    }

    pub fn kind(self, id: PanelId) -> Option<PanelKind> {
        self.entries
            .try_with_value(|e| e.get(&id).map(|e| e.kind))
            .flatten()
    }

    /// Returns the kind of panel `id`, subscribing to panel open/replace updates.
    pub fn tracked_kind(self, id: PanelId) -> Option<PanelKind> {
        self.open
            .with(|o| o.iter().rev().find(|(own, _)| *own == id).map(|(_, k)| *k))
    }

    /// Returns all panels of `kind` in creation order.
    pub fn of_kind(self, kind: PanelKind) -> Vec<PanelId> {
        self.open.with(|o| {
            o.iter()
                .filter(|(_, k)| *k == kind)
                .map(|(id, _)| *id)
                .collect()
        })
    }

    /// Disposes of the model of panel `id` and everything that it owns.
    pub fn remove(self, id: PanelId) {
        let entry = self.entries.try_update_value(|e| e.remove(&id)).flatten();
        if let Some(entry) = entry {
            self.open.update(|o| o.retain(|(own, _)| *own != id));
            entry.scope.unmount();
        }
    }
}

impl Default for Panels {
    fn default() -> Self {
        Self::new()
    }
}
