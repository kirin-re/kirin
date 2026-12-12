//! The Follow target window, which lists the targets of an address that leads to several.
//!
//! Each program view has at most one. The window does not block the rest of the app, stays bound
//! to its view, and keeps working when the view navigates elsewhere.

use std::cell::RefCell;
use std::collections::HashMap;

use crate::panels::sidebar::{ReferenceTable, ReferenceTableViewProps};
use crate::state::App;
use kirin_app::context::ProgramContext;
use kirin_app::navigation::PanelId;
use zgui::prelude::*;
use zgui::reactive::{RenderEffect, UnsyncCallback};

use crate::widgets::window::{WindowBarProps, WindowFrameProps};

/// An open window's state, for raising and retargeting it.
#[derive(Copy, Clone)]
struct Window {
    context: RwSignal<ProgramContext, LocalStorage>,
    table: ReferenceTable,
    closed: RwSignal<bool, LocalStorage>,
}

thread_local! {
    static OPEN: RefCell<HashMap<PanelId, Window>> = RefCell::new(HashMap::new());
}

fn dialog_key(source: PanelId) -> String {
    format!("targets:{source}")
}

/// Opens the Follow target window for the selection in `context`.
///
/// A window that is already open for the program view is pointed at the new address and raised.
pub fn open(context: ProgramContext) {
    let app = App::get();
    let source = context.source;
    let open = OPEN.with_borrow(|o| o.get(&source).copied());
    if let Some(window) = open
        && let Some(handle) = app.dialogs.get(&dialog_key(source))
    {
        let address = context.address();
        window.context.set(context.clone());
        window.closed.set(false);
        window.table.show(context, address);
        handle.focus();
        return;
    }
    let title = format!("Follow target: {}", context.program.name);
    let options = crate::widgets::window::options(title.clone())
        .with_size(800., 540.)
        .with_min_size(600., 300.);
    let opened = app.dialogs.open(dialog_key(source), options, move || {
        let context = context.clone();
        let title = title.clone();
        view! { Targets(context = context, title = title) }
    });
    if opened.is_none() {
        log::warn!(target: "kirin::ui", "Could not open Follow target: no window registry");
    }
}

#[component]
fn Targets(context: ProgramContext, title: String) -> impl IntoView {
    let app = App::get();
    let handle = use_window();
    let source = context.source;
    let table = ReferenceTable::new(true, false);
    let window = Window {
        context: RwSignal::new_local(context.clone()),
        table,
        closed: RwSignal::new_local(false),
    };
    OPEN.with_borrow_mut(|o| o.insert(source, window));
    on_cleanup_local(move || {
        OPEN.with_borrow_mut(|o| o.remove(&source));
    });
    table.show(context.clone(), context.address());
    // Follows the program view's latest program, keeping the address the window was opened for.
    let sync = RenderEffect::new(move |_| {
        let (image, space) = window
            .context
            .with_untracked(|c| (c.program.image.clone(), c.program.address_space.clone()));
        let current = app.hub.contexts.with(|c| {
            c.get(&source)
                .filter(|c| c.program.image == image && c.program.address_space == space)
                .cloned()
        });
        // Knowledge edits rebuild the rows too.
        app.hub.projects.track();
        window.closed.set(current.is_none());
        if let Some(current) = current {
            window.context.set(current.clone());
            table.show(current, table.shown());
        }
    });
    on_cleanup_local(move || drop(sync));
    let activate = UnsyncCallback::new(move |address: u64| {
        if window.closed.get_untracked() {
            return;
        }
        let context = window.context.get_untracked();
        if context.program.regions.iter().any(|r| r.contains(address)) {
            crate::panels::program::navigate(source, address);
        }
    });
    let note = Signal::derive_local(move || {
        if window.closed.get() {
            ". Source view closed".to_owned()
        } else {
            String::new()
        }
    });
    let close = handle.clone();
    let escape = handle.clone();
    // The table takes focus once it exists.
    let focus = table.table.port;
    let focused = RenderEffect::new(move |_| {
        if focus.get().is_some() {
            focus.focus();
        }
    });
    on_cleanup_local(move || drop(focused));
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
                WindowBar(title = title, on_close = UnsyncCallback::new(move |()| close.close()))
                ReferenceTableView(model = table, on_activate = activate, note = note)
            }
        }
    }
}
