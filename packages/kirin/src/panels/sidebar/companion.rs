//! Shared sidebar panel model.
//!
//! The Inventory, Context, and References panels share one model.
//!
//! The three panels have one panel type and differ only in their role. Each is bound to a program
//! view and saved in the session.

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

/// Kind of the Inventory panel. The dock and session use it.
pub const INVENTORY: PanelKind = "inventory";
/// Kind of the Context panel.
pub const CONTEXT: PanelKind = "context";
/// Kind of the References panel.
pub const REFERENCES: PanelKind = "references";

/// Sidebar panel role of a `Companion`.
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

/// Model of a sidebar panel that contains all of the state of the panel.
///
/// The dock rebuilds the view on every mount, so the state cannot live in the view.
#[derive(Clone, Copy)]
pub struct Companion {
    pub role: Role,
    pub bound: Bound,
    /// State of the Inventory. Only the Inventory role has one.
    pub inventory: Option<Inventory>,
    /// State of the References panel. Only the References role has one.
    pub references: Option<References>,
}

impl Companion {
    /// Creates and stores the model of panel `id` in `role`, following `binding`.
    pub fn insert(id: PanelId, role: Role, binding: Binding) -> Self {
        let app = App::get();
        app.panels.insert(id, role.kind(), move || {
            let bound = Bound::new(binding);
            Self {
                role,
                bound,
                inventory: (role == Role::Inventory).then(|| Inventory::new(id, bound)),
                references: (role == Role::References).then(References::new),
            }
        })
    }

    /// Returns the model of panel `id`, or `None` if it is not a sidebar panel.
    pub fn get(id: PanelId) -> Option<Self> {
        let app = App::get();
        app.panels.get::<Self>(id)
    }

    /// Returns the state of the panel in the form in which the session saves it.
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
    /// `role` comes from the panel kind. A role saved in the session overrides it.
    pub fn restore(id: PanelId, role: Role, value: &serde_json::Value) -> Self {
        // Sessions saved under the name "explorer" restore the Inventory.
        let role = match value["role"].as_str() {
            Some("inventory" | "explorer") => Role::Inventory,
            Some("context") => Role::Context,
            Some("references") => Role::References,
            _ => role,
        };
        let binding =
            serde_json::from_value(value["binding"].clone()).unwrap_or(Binding::FollowActive);
        let this = Self::insert(id, role, binding);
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
