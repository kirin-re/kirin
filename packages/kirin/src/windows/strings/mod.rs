//! Strings window with every string that the program defines.
//!
//! There is one window per program view, and it does not block the rest of the app. The list can be
//! filtered and sorted, and selecting a row navigates the view. The table is rebuilt when analysis
//! or knowledge changes. The rebuild keeps the sort, filter, and selected string.

mod rows;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use crate::state::App;
use crate::widgets::icons;
use kirin_app::commands;
use kirin_app::context::ProgramContext;
use kirin_app::navigation::PanelId;
use zgui::prelude::*;
use zgui::reactive::{RenderEffect, UnsyncCallback};

use self::rows::Rows;
use crate::widgets::filter::FilterProps;
use crate::widgets::table::{TableProps, TableState};
use crate::widgets::window::{WindowBarProps, WindowFrameProps};

/// Open Strings window of a program view. `open` raises it or points it at a new context.
#[derive(Copy, Clone)]
struct Window {
    context: RwSignal<ProgramContext, LocalStorage>,
}

thread_local! {
    /// Open Strings windows keyed by the program view that each one shows.
    static OPEN: RefCell<HashMap<PanelId, Window>> = RefCell::new(HashMap::new());
}

fn dialog_key(source: PanelId) -> String {
    format!("strings:{source}")
}

/// Opens the Strings window of the program view of `context`, or raises it.
pub fn open(context: ProgramContext) {
    let app = App::get();
    let source = context.source;
    let open = OPEN.with_borrow(|o| o.get(&source).copied());
    if let Some(window) = open
        && let Some(handle) = app.dialogs.get(&dialog_key(source))
    {
        window.context.set(context);
        handle.focus();
        return;
    }
    let title = tr!("strings-title", program = context.program.name.as_str());
    let options = crate::widgets::window::options(title.clone())
        .with_size(900., 600.)
        .with_min_size(480., 300.);
    let opened = app.dialogs.open(dialog_key(source), options, move || {
        let context = context.clone();
        view! { Strings(context = context) }
    });
    if opened.is_none() {
        log::warn!(target: "kirin::ui", "Could not open strings: no window registry");
    }
}

#[component]
fn Strings(context: ProgramContext) -> impl IntoView {
    let app = App::get();
    let handle = use_window();
    let source = context.source;
    let shown = RwSignal::new_local(context.clone());
    let latest = RwSignal::new_local(context.clone());
    OPEN.with_borrow_mut(|o| o.insert(source, Window { context: shown }));
    on_cleanup_local(move || {
        OPEN.with_borrow_mut(|o| o.remove(&source));
    });
    let columns = rows::columns();
    let table = TableState::new(&columns);
    let query = RwSignal::new_local(String::new());
    let rows = StoredValue::new_local(Rows::default());
    let generation = RwSignal::new_local(0_u64);
    let closed = RwSignal::new_local(false);
    // Program and knowledge revision from which the rows were built. A sync that finds the same
    // pair skips the rebuild.
    let built = StoredValue::new_local(None::<(usize, u64)>);
    let building = StoredValue::new_local(0_u64);

    // Builds run under the owner of the window. Running this effect again (on a selection move, for
    // example) must not cancel a build in flight.
    let owner = zgui::reactive::Owner::current();
    // The window follows the newest program of the program view. Analysis and knowledge changes
    // replace it.
    let sync = RenderEffect::new(move |_| {
        let wanted = shown.with(|c| {
            (
                c.source,
                c.program.image.clone(),
                c.program.address_space.clone(),
            )
        });
        let current = app.hub.contexts.with(|c| {
            c.get(&wanted.0)
                .filter(|c| c.program.image == wanted.1 && c.program.address_space == wanted.2)
                .cloned()
        });
        closed.set(current.is_none());
        let Some(current) = current else {
            return;
        };
        // The window moves to the newest program, which the title and row menus read.
        if latest.with_untracked(|l| !Arc::ptr_eq(&l.program, &current.program)) {
            latest.set(current.clone());
            shown.update_untracked(|c| *c = current.clone());
        }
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
        match &owner {
            Some(owner) => {
                owner.with(|| spawn_local(build));
            }
            None => {
                spawn_local(build);
            }
        }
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

    // Selecting a row navigates the program view to its address.
    let navigate = move |position: usize| {
        let address = rows.with_value(|r| r.at(position).map(|row| row.address));
        rows.update_value(|r| r.selected = address);
        if let Some(address) = address
            && !closed.get_untracked()
        {
            crate::panels::program::navigate(source, address);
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
        let context = latest.get_untracked();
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
    let title = move || latest.with(|c| tr!("strings-title", program = c.program.name.as_str()));
    let close = handle.clone();
    let escape = handle.clone();
    let filter = NodeRef::new();
    let focus = RenderEffect::new(move |_| {
        if filter.get().is_some() {
            filter.focus();
        }
    });
    on_cleanup_local(move || drop(focus));
    view! {
        WindowFrame {
            column(
                class = "kirin-window__body",
                on:key_down = move |ev| {
                    if ev.key == Key::Named(NamedKey::Escape) && ev.modifiers.is_empty() {
                        ev.prevent_default();
                        escape.close();
                    }
                }
            ) {
                WindowBar(title = Signal::derive_local(title), on_close = UnsyncCallback::new(move |()| close.close()))
                row(class = "kirin-table__toolbar") {
                    Filter(
                        value = query,
                        placeholder = tr!("strings-filter"),
                        node_ref = filter,
                        on:key_down = on_filter_key
                    )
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
                    label = tr!("window-strings")
                )
                row(class = "kirin-table__footer") {
                    text {{footer}}
                    if move || closed.get() {
                        text {{tr!("widget-program-view-closed")}}
                    } else {}
                }
            }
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
