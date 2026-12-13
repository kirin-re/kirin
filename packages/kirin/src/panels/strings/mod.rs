//! Strings panel with every string that the program of the followed view defines.
//!
//! The list can be filtered and sorted, and selecting a row navigates the program view. The table is
//! rebuilt when analysis or knowledge changes. The rebuild keeps the sort, filter, and selected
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
use crate::widgets::filter::FilterProps;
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
                let query = state["query"]
                    .as_str()
                    .ok_or("the saved Strings panel has no query")?;
                strings.query.set(query.to_owned());
                Ok(())
            }),
        }),
    }
}

/// Registers the Strings panel kind and the Strings command, which shows the panel of the window.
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

/// State of a Strings panel. It is kept while the view of the panel is rebuilt.
#[derive(Clone, Copy)]
pub struct Strings {
    pub query: RwSignal<String, LocalStorage>,
    rows: StoredValue<Rows, LocalStorage>,
    /// Counter that rises whenever `rows` changes, so that the table draws the new rows.
    generation: RwSignal<u64, LocalStorage>,
    table: TableState,
}

impl Strings {
    /// Creates the state of a Strings panel that lists the strings of the program of `bound`.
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
        // Program and knowledge revision from which the rows were built. A sync that finds the same
        // pair skips the rebuild.
        let built = StoredValue::new_local(None::<(usize, u64)>);
        let building = StoredValue::new_local(0_u64);
        // Builds run under the owner of the panel, not of the effect, so that running the effect
        // again does not cancel a build in flight.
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
            Filter(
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

/// Returns the detail of the empty table of a program without strings.
///
/// The Define string command is given with its current key, if it has one.
fn none_detail() -> String {
    let label = commands::DEFINE_STRING.label();
    let command = match App::get().keymap.label(&commands::DEFINE_STRING.id) {
        Some(key) => tr!("label-with-shortcut", label = label, shortcut = key),
        None => label,
    };
    tr!("strings-none-detail", command = command)
}
