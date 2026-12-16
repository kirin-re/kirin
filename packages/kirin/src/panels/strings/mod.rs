//! Strings panel listing every string defined in the followed view's program.
//!
//! The list can be filtered and sorted, and selecting a row navigates the program view. The table
//! rebuilds when analysis or knowledge changes while keeping the sort, filter, and selected
//! string.

mod rows;

use std::rc::Rc;
use std::sync::Arc;

use crate::state::App;
use crate::state::panels::{PanelKind, Placement};
use crate::widgets::icons;
use kirin_app::commands;
use kirin_app::navigation::Binding;
use serde_json::json;
use zgui::prelude::*;
use zgui::reactive::{RenderEffect, UnsyncCallback};

use self::rows::Rows;
use crate::panels::bound::{self, Bound, BoundToggleProps, Kind, State};
use crate::widgets::search_bar::SearchBarProps;
use crate::widgets::table::{TableProps, TableState};

/// Kind of the Strings panel.
pub const KIND: PanelKind = "strings";

/// Returns the description of the Strings panel kind.
pub fn kind() -> Kind<Strings> {
    Kind {
        id: KIND,
        title: Rc::new(|| tr!("panel-strings")),
        placement: Placement::Detached(900.0, 600.0),
        create: Rc::new(|_, bound| Strings::new(bound)),
        view: Rc::new(|strings, bound| {
            AnyView::new(view! { StringsView(strings = strings, bound = bound) })
        }),
        state: Some(State {
            save: Rc::new(|strings: Strings| json!({ "query": strings.query.get() })),
            restore: Rc::new(|strings: Strings, state| {
                let query = parse_saved_query(state)?;
                strings.query.set(query);
                Ok(())
            }),
        }),
    }
}

/// Registers the Strings panel kind and the Strings command to show the window's panel.
pub fn register() {
    bound::register(kind());
    App::get().commands.register_with_state(
        &commands::STRINGS,
        |invocation| {
            bound::reveal(&kind(), invocation.window, Binding::FollowActive);
        },
        bound::needs_program,
    );
}

/// State for a Strings panel, preserved across view rebuilds.
#[derive(Clone, Copy)]
pub struct Strings {
    pub query: RwSignal<String, LocalStorage>,
    rows: StoredValue<Rows, LocalStorage>,
    /// Counter incremented whenever `rows` changes so that the table redraws.
    generation: RwSignal<u64, LocalStorage>,
    table: TableState,
}

impl Strings {
    /// Creates a Strings panel state listing strings from `bound`'s program.
    ///
    /// The rows are rebuilt until the current reactive owner is cleaned up.
    pub fn new(bound: Bound) -> Self {
        let app = App::get();
        let this = Self {
            query: RwSignal::new_local(String::new()),
            rows: StoredValue::new_local(Rows::default()),
            generation: RwSignal::new_local(0),
            table: TableState::new(&rows::columns()),
        };
        let Self {
            query,
            rows,
            generation,
            table,
        } = this;
        // Program and knowledge revision used for the last build; skip rebuilding if unchanged.
        let built = StoredValue::new_local(None::<(usize, u64)>);
        let building = StoredValue::new_local(0_u64);
        // Run builds under the panel's owner rather than the effect so that re-running the effect
        // does not cancel an in-flight build.
        let owner = zgui::reactive::Owner::current()
            .expect("the model of a Strings panel is created under the owner of its panel");
        let sync = RenderEffect::new(move |_| {
            // Moving the selection changes the context but not its strings, so only a new program
            // rebuilds the rows.
            if bound.program.with(Option::is_none) {
                return;
            }
            let current = bound
                .context()
                .expect("a bound panel with a program has a retained context");
            let knowledge = app.hub.knowledge(&current.program.image);
            let revision = knowledge.as_ref().map_or(0, |k| k.revision());
            let key = (Arc::as_ptr(&current.program) as usize, revision);
            if built.with_value(|b| *b == Some(key)) {
                return;
            }
            built.set_value(Some(key));
            let request = building.with_value(|b| b + 1);
            building.set_value(request);
            let build = async move {
                let list = zgui::reactive::blocking(move || {
                    kirin_app::strings::rows(
                        &current.program,
                        &current.references,
                        knowledge.as_deref(),
                    )
                })
                .await;
                if building.try_get_value() != Some(request) {
                    return;
                }
                let (sort, selected) = rows.with_value(|r| (r.sort, r.selected));
                let mut next = Rows::new(list, sort, selected);
                next.filter(&query.get_untracked());
                let position = selected.and_then(|address| next.position(address));
                if position.is_none() {
                    next.selected = None;
                }
                rows.set_value(next);
                table.selected.set(position);
                generation.update(|g| *g += 1);
            };
            owner.with(|| spawn_local(build));
        });
        // Changing the filter narrows the rows, scrolls to the top, and clears the selection.
        let filtering = RenderEffect::new(move |_| {
            let query = query.get();
            rows.update_value(|r| {
                r.filter(&query);
                r.selected = None;
            });
            table.selected.set(None);
            table.scroll_to_top();
            generation.update(|g| *g += 1);
        });
        // Sorting keeps the selected string selected.
        let sorting = RenderEffect::new(move |_| {
            let sort = table.sort.get();
            let position = rows.try_update_value(|r| {
                r.sort = sort;
                r.sort_visible();
                r.selected.and_then(|address| r.position(address))
            });
            let position = position.flatten();
            table.selected.set(position);
            if let Some(position) = position {
                table.reveal(position);
            }
            generation.update(|g| *g += 1);
        });
        on_cleanup_local(move || {
            drop(sync);
            drop(filtering);
            drop(sorting);
        });
        this
    }
}

#[component]
fn StringsView(strings: Strings, bound: Bound) -> impl IntoView {
    let Strings {
        query,
        rows,
        generation,
        table,
    } = strings;
    let columns = rows::columns();

    // Selecting a row navigates the program view to its address.
    let navigate = move |position: usize| {
        let address = rows.with_value(|r| r.at(position).map(|row| row.address));
        rows.update_value(|r| r.selected = address);
        if let Some(address) = address
            && !bound.source_closed.get_untracked()
            && let Some(context) = bound.context()
        {
            crate::panels::program::navigate(context.source, address);
        }
    };
    let select = UnsyncCallback::new(navigate);
    let activate = UnsyncCallback::new(navigate);
    let count = Signal::derive_local(move || {
        generation.track();
        rows.with_value(|r| r.visible.len())
    });
    let empty = Signal::derive_local(move || {
        generation.track();
        rows.with_value(|r| {
            if !r.visible.is_empty() {
                None
            } else if r.rows.is_empty() {
                Some((icons::INBOX, tr!("strings-none"), none_detail()))
            } else {
                Some((
                    icons::SEARCH,
                    tr!("strings-no-matches"),
                    tr!("try-different-filter"),
                ))
            }
        })
    });
    let cell: crate::widgets::table::Cell = Rc::new(move |position, column| {
        let (text, unreferenced) = rows.with_value(|r| {
            (
                r.cell(position, column),
                r.at(position).is_some_and(|row| row.references == 0),
            )
        });
        let tone = match column {
            4 if unreferenced => "muted",
            0 | 3 | 4 => "number",
            1 => "variable",
            2 => "muted",
            _ => "string",
        };
        AnyView::new(view! {
            text(
                class = "kirin-table__td kirin-ellipsis",
                attr:data-mono = (column != 2).then(String::new),
                attr:data-tone = tone
            ) {{text}}
        })
    });
    let menu: crate::widgets::table::Menu = Rc::new(move |position| {
        let context = bound.context()?;
        let address = rows.with_value(|r| r.at(position).map(|row| row.address))?;
        Some((context, address))
    });
    let footer = move || {
        generation.track();
        rows.with_value(Rows::footer)
    };
    // Down from the filter moves into the table.
    let on_filter_key = move |ev: &mut EventCx<'_, events::KeyDown>| {
        if ev.key == Key::Named(NamedKey::ArrowDown)
            && ev.modifiers.is_empty()
            && count.get_untracked() > 0
        {
            ev.prevent_default();
            table.port.focus();
            navigate(0);
            table.selected.set(Some(0));
            table.reveal(0);
        }
    };
    view! {
        row(class = "kirin-table__toolbar") {
            SearchBar(
                value = query,
                placeholder = tr!("strings-filter"),
                on:key_down = on_filter_key
            )
            BoundToggle(bound = bound)
        }
        Table(
            state = table,
            columns = columns,
            count = count,
            generation = generation,
            cell = cell,
            menu = menu,
            empty = empty,
            on_select = select,
            on_activate = activate,
            label = tr!("panel-strings")
        )
        row(class = "kirin-table__footer") {
            text {{footer}}
        }
    }
}

/// Returns the empty-state detail text for a program with no strings.
///
/// Includes the Define string command's current shortcut, if bound.
fn none_detail() -> String {
    let label = commands::DEFINE_STRING.label();
    let command = match App::get().keymap.label(&commands::DEFINE_STRING.id) {
        Some(key) => tr!("label-with-shortcut", label = label, shortcut = key),
        None => label,
    };
    tr!("strings-none-detail", command = command)
}

/// Parses the saved query of a Strings panel, defaulting missing or null fields from older layouts.
fn parse_saved_query(state: &serde_json::Value) -> Result<String, String> {
    if state.is_null() {
        return Ok(String::new());
    }
    let Some(object) = state.as_object() else {
        return Err("the saved Strings panel state is not an object".into());
    };
    match object.get("query") {
        None | Some(serde_json::Value::Null) => Ok(String::new()),
        Some(value) => value
            .as_str()
            .ok_or_else(|| "the saved Strings panel query is not a string".into())
            .map(str::to_owned),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restore_defaults_missing_or_null_query() {
        assert_eq!(parse_saved_query(&serde_json::Value::Null).unwrap(), "");
        assert_eq!(parse_saved_query(&json!({})).unwrap(), "");
        assert_eq!(parse_saved_query(&json!({ "query": null })).unwrap(), "");
        assert_eq!(
            parse_saved_query(&json!({ "query": "http" })).unwrap(),
            "http"
        );
    }

    #[test]
    fn restore_rejects_malformed_query() {
        assert!(parse_saved_query(&json!(123)).is_err());
        assert!(parse_saved_query(&json!({ "query": 123 })).is_err());
    }
}
