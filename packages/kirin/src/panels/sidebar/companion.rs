//! The model shared by Inventory and Context panels.
//!
//! Both are one panel type with two roles. Each is bound to a program view and saved with the
//! session.

use std::collections::BTreeSet;

use crate::state::App;
use crate::state::panels::PanelKind;
use kirin_app::inventory::Category;
use kirin_app::navigation::{Binding, PanelId};
use serde_json::json;
use zgui::prelude::*;

use crate::panels::sidebar::bound::Bound;
use crate::panels::sidebar::inventory::Inventory;
use crate::windows::references::ReferenceTable;

/// The Inventory's panel kind, as the dock and the session name it.
pub const INVENTORY: PanelKind = "inventory";
/// The Context panel's kind.
pub const CONTEXT: PanelKind = "context";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role {
    Inventory,
    Context,
}

impl Role {
    pub const fn kind(self) -> PanelKind {
        match self {
            Self::Inventory => INVENTORY,
            Self::Context => CONTEXT,
        }
    }

    pub const fn title(self) -> &'static str {
        match self {
            Self::Inventory => "Inventory",
            Self::Context => "Context",
        }
    }
}

/// The model of a sidebar panel. All of the panel's state lives here, since its view is rebuilt on
/// every mount.
#[derive(Clone, Copy)]
pub struct Companion {
    pub role: Role,
    pub bound: Bound,
    /// State of the Inventory. `None` for a Context panel.
    pub inventory: Option<Inventory>,
    /// If true, the Context panel shows References rather than Details.
    pub references_tab: RwSignal<bool, LocalStorage>,
    /// The references table of a Context panel. `None` for the Inventory.
    pub references: Option<ReferenceTable>,
}

impl Companion {
    /// Creates panel `id`'s model in the panel store.
    pub fn insert(app: App, id: PanelId, role: Role, binding: Binding) -> Self {
        app.panels.insert(id, role.kind(), move || {
            let bound = Bound::new(app, binding);
            Self {
                role,
                bound,
                inventory: (role == Role::Inventory).then(|| Inventory::new(app, id, bound)),
                references_tab: RwSignal::new_local(false),
                references: (role == Role::Context).then(|| ReferenceTable::new(false, true)),
            }
        })
    }

    /// Returns panel `id`'s model, if it is a sidebar panel.
    pub fn get(app: App, id: PanelId) -> Option<Self> {
        app.panels.get::<Self>(id)
    }

    /// Returns what the session keeps of the panel.
    pub fn save(self) -> serde_json::Value {
        let role = match self.role {
            Role::Inventory => "inventory",
            Role::Context => "context",
        };
        let (query, collapsed) = self.inventory.map_or_else(Default::default, |inventory| {
            (inventory.query.get(), inventory.collapsed.get())
        });
        json!({
            "role": role,
            "binding": self.bound.binding.get(),
            "query": query,
            "collapsed_groups": collapsed,
            "context_tab": if self.references_tab.get() { "references" } else { "details" },
        })
    }

    /// Creates the model of panel `id` from its saved state.
    ///
    /// `role` comes from the panel kind. The saved value also names it.
    pub fn restore(app: App, id: PanelId, role: Role, value: &serde_json::Value) -> Self {
        // "explorer" is the Inventory's name before 2026-11-28.
        let role = match value["role"].as_str() {
            Some("inventory" | "explorer") => Role::Inventory,
            Some("context") => Role::Context,
            _ => role,
        };
        let binding =
            serde_json::from_value(value["binding"].clone()).unwrap_or(Binding::FollowActive);
        let this = Self::insert(app, id, role, binding);
        this.references_tab
            .set(value["context_tab"] == "references");
        if let Some(inventory) = this.inventory {
            let collapsed: BTreeSet<Category> =
                serde_json::from_value(value["collapsed_groups"].clone()).unwrap_or_default();
            inventory.collapsed.set(collapsed);
            if let Some(query) = value["query"].as_str() {
                inventory.query.set(query.to_owned());
            }
        }
        this
    }
}
