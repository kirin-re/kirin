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
use serde_json::{Value, json};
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
                let (collapsed, query) = parse_saved_state(state)?;
                inventory.collapsed.set(collapsed);
                inventory.query.set(query);
                Ok(())
            }),
        }),
    }
}

/// Parses saved Inventory panel state, defaulting missing or null fields from older layouts.
fn parse_saved_state(state: &Value) -> Result<(BTreeSet<Category>, String), String> {
    if state.is_null() {
        return Ok((BTreeSet::new(), String::new()));
    }
    let Some(object) = state.as_object() else {
        return Err("the saved Inventory state is not an object".into());
    };
    let collapsed = match object.get("collapsed_groups") {
        None | Some(Value::Null) => BTreeSet::new(),
        Some(value) => serde_json::from_value(value.clone()).map_err(|error| error.to_string())?,
    };
    let query = match object.get("query") {
        None | Some(Value::Null) => String::new(),
        Some(value) => value
            .as_str()
            .ok_or("the saved Inventory query is not a string")?
            .to_owned(),
    };
    Ok((collapsed, query))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restore_defaults_missing_or_null_fields() {
        assert_eq!(
            parse_saved_state(&Value::Null).unwrap(),
            (BTreeSet::new(), String::new())
        );
        assert_eq!(
            parse_saved_state(&json!({})).unwrap(),
            (BTreeSet::new(), String::new())
        );
        assert_eq!(
            parse_saved_state(&json!({ "query": "main" })).unwrap(),
            (BTreeSet::new(), "main".into())
        );
        assert_eq!(
            parse_saved_state(&json!({ "query": null, "collapsed_groups": null })).unwrap(),
            (BTreeSet::new(), String::new())
        );
    }

    #[test]
    fn restore_round_trips_valid_state() {
        let state = json!({
            "query": "init",
            "collapsed_groups": ["Code", "Data"],
        });
        let (collapsed, query) = parse_saved_state(&state).unwrap();
        assert_eq!(query, "init");
        assert_eq!(collapsed, BTreeSet::from([Category::Code, Category::Data]));
    }

    #[test]
    fn restore_rejects_malformed_types() {
        assert!(parse_saved_state(&json!("bad")).is_err());
        assert!(parse_saved_state(&json!({ "collapsed_groups": 42 })).is_err());
        assert!(parse_saved_state(&json!({ "query": 42 })).is_err());
    }
}
