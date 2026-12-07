//! Keeps the state of every open panel.
//!
//! A panel's view is rebuilt every time it is mounted, which happens when its tab moves to another
//! group, when the panel is detached, or when a layout is restored. Anything a panel needs to keep
//! therefore lives in its model. Models are created here, each under its own reactive owner, and
//! are disposed of when the panel closes.

use std::any::Any;
use std::collections::HashMap;
use std::rc::Rc;

use kirin_app::navigation::PanelId;
use zgui::prelude::*;
use zgui::reactive::{Mounted, Scope};

/// Name of a panel kind, as the dock and the session record it.
pub type PanelKind = &'static str;

/// Describes how the workspace shows and saves panels of one kind.
///
/// Each screen module registers its kinds with [`Panels::register_kind`].
#[derive(Clone)]
pub struct KindSpec {
    /// Returns the tab title.
    pub title: Rc<dyn Fn(PanelId) -> String>,
    /// Returns the tab tooltip.
    pub tooltip: Rc<dyn Fn(PanelId) -> Option<String>>,
    /// Builds the panel's view. Called on every mount, so the view must not keep any state.
    pub view: Rc<dyn Fn(PanelId) -> AnyView>,
    /// Extra items for the panel's ⋯ menu.
    pub menu: Option<Rc<dyn Fn(PanelId) -> AnyView>>,
    /// The panel's state for the session, `None` when it is not restored.
    pub save: Rc<dyn Fn(PanelId) -> Option<serde_json::Value>>,
    /// Creates panel `id`'s model from saved state (inserting it into [`Panels`]).
    pub restore: Rc<dyn Fn(PanelId, serde_json::Value) -> Result<(), String>>,
    /// The panel was added to a window or moved to another one.
    pub placed: Option<Rc<dyn Fn(PanelId, crate::state::hub::WindowKey)>>,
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
    kinds: StoredValue<HashMap<PanelKind, KindSpec>, LocalStorage>,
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
        }
    }

    /// Registers how panels of `kind` are shown and saved.
    pub fn register_kind(self, kind: PanelKind, spec: KindSpec) {
        self.kinds.update_value(|k| {
            k.insert(kind, spec);
        });
    }

    /// Returns the description of panels of `kind`.
    pub fn spec(self, kind: PanelKind) -> Option<KindSpec> {
        self.kinds.with_value(|k| k.get(kind).cloned())
    }

    /// Returns the description of the kind of panel `id`.
    pub fn spec_of(self, id: PanelId) -> Option<KindSpec> {
        self.spec(self.kind(id)?)
    }

    /// Creates the model of panel `id`, built by `build` under the panel's own owner.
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

    /// Returns every panel of `kind` in the order they were created.
    pub fn of_kind(self, kind: PanelKind) -> Vec<PanelId> {
        self.open.with(|o| {
            o.iter()
                .filter(|(_, k)| *k == kind)
                .map(|(id, _)| *id)
                .collect()
        })
    }

    /// Returns every panel model of type `M`.
    ///
    /// The result updates when panels open or close, not when a model's contents change.
    pub fn models<M: Clone + 'static>(self) -> Vec<(PanelId, M)> {
        let ids = self
            .open
            .with(|o| o.iter().map(|(id, _)| *id).collect::<Vec<_>>());
        ids.into_iter()
            .filter_map(|id| Some((id, self.get::<M>(id)?)))
            .collect()
    }

    /// Disposes of panel `id`'s model and everything it owns.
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
