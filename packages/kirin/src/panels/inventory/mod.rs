//! Inventory panel of symbols, annotations, types, and memory regions.

mod arrange;
mod entry;
mod group;
mod grouped;
mod items;
mod layout;
mod list;
mod model;
mod open;
mod rename;
mod sections;
mod tip;
mod view;

use std::collections::BTreeSet;
use std::rc::Rc;

use kirin_app::commands;
use kirin_app::inventory::Category;
use serde_json::json;
use zgui::prelude::*;

use crate::panels::bound::{self, Kind, State};
use crate::state::App;
use crate::state::panels::{PanelKind, Placement};

pub use model::Inventory;
use view::InventoryViewProps;

/// Kind of the Inventory panel, used by the dock and session.
pub const KIND: PanelKind = "inventory";

/// Returns the description of the Inventory panel kind.
pub fn kind() -> Kind<Inventory> {
    Kind {
        id: KIND,
        title: Rc::new(|| tr!("panel-inventory")),
        placement: Placement::Docked,
        create: Rc::new(Inventory::new),
        view: Rc::new(|inventory, bound| {
            AnyView::new(view! { InventoryView(inventory = inventory, bound = bound) })
        }),
        state: Some(State {
            save: Rc::new(|inventory: Inventory| {
                json!({
                    "query": inventory.query.get(),
                    "collapsed_groups": inventory.collapsed.get(),
                })
            }),
            restore: Rc::new(|inventory: Inventory, state| {
                let collapsed: BTreeSet<Category> =
                    serde_json::from_value(state["collapsed_groups"].clone())
                        .map_err(|error| error.to_string())?;
                let query = state["query"]
                    .as_str()
                    .ok_or("the saved Inventory has no query")?;
                inventory.collapsed.set(collapsed);
                inventory.query.set(query.to_owned());
                Ok(())
            }),
        }),
    }
}

/// Registers the Inventory panel kind and the command that adds an Inventory panel.
pub fn register() {
    bound::register(kind());
    App::get()
        .commands
        .register(&commands::INVENTORY, |invocation| {
            bound::add(&kind(), invocation.window);
        });
}
