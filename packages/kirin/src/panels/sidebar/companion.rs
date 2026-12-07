//! The model shared by the Inventory, Context and References panels.
//!
//! They are one panel type with three roles. Each is bound to a program view and saved with the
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
use crate::panels::sidebar::references::References;

/// The Inventory's panel kind, as the dock and the session name it.
pub const INVENTORY: PanelKind = "inventory";
/// The Context panel's kind.
pub const CONTEXT: PanelKind = "context";
/// The References panel's kind.
pub const REFERENCES: PanelKind = "references";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role {
    Inventory,
    Context,
    References,
}

impl Role {
    pub const fn kind(self) -> PanelKind {
        match self {
            Self::Inventory => INVENTORY,
            Self::Context => CONTEXT,
            Self::References => REFERENCES,
        }
    }

    pub const fn title(self) -> &'static str {
        match self {
            Self::Inventory => "Inventory",
            Self::Context => "Context",
            Self::References => "References",
        }
    }
}

/// The model of a sidebar panel. All of the panel's state lives here, since its view is rebuilt on
/// every mount.
#[derive(Clone, Copy)]
pub struct Companion {
    pub role: Role,
    pub bound: Bound,
    /// State of the Inventory. `None` for the other roles.
    pub inventory: Option<Inventory>,
    /// State of a References panel. `None` for the other roles.
    pub references: Option<References>,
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
                references: (role == Role::References).then(References::new),
            }
        })
    }

    /// Returns panel `id`'s model, if it is a sidebar panel.
    pub fn get(app: App, id: PanelId) -> Option<Self> {
        app.panels.get::<Self>(id)
    }

    /// Returns what the session keeps of the panel.
    pub fn save(self) -> serde_json::Value {
        let role = self.role.kind();
        let (query, collapsed) = self.inventory.map_or_else(Default::default, |inventory| {
            (inventory.query.get(), inventory.collapsed.get())
        });
        json!({
            "role": role,
            "binding": self.bound.binding.get(),
            "query": query,
            "collapsed_groups": collapsed,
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
            Some("references") => Role::References,
            _ => role,
        };
        let binding =
            serde_json::from_value(value["binding"].clone()).unwrap_or(Binding::FollowActive);
        let this = Self::insert(app, id, role, binding);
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
