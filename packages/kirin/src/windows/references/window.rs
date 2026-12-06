//! The References window.
//!
//! Each program view has at most one, plus one more for Follow target. The window does not block
//! the rest of the app, stays bound to its view, and keeps working when the view navigates
//! elsewhere.

use std::cell::RefCell;
use std::collections::HashMap;

use crate::state::App;
use kirin_app::context::ProgramContext;
use kirin_app::navigation::PanelId;
use zgui::prelude::*;
use zgui::reactive::{RenderEffect, UnsyncCallback};
use zgui_ui::prelude::*;

use super::table::{ReferenceTable, ReferenceTableViewProps};
use crate::widgets::window::{WindowBarProps, WindowFrameProps};

/// Key of a References window. It holds the program view and whether the window lists only targets,
/// as it does for Follow target.
type WindowKey = (PanelId, bool);

/// An open window's state, for raising and retargeting it.
#[derive(Copy, Clone)]
struct Window {
    context: RwSignal<ProgramContext, LocalStorage>,
    table: ReferenceTable,
    last_seen: StoredValue<u64, LocalStorage>,
    closed: RwSignal<bool, LocalStorage>,
}

impl Window {
    /// Shows `context`'s selection, as when the window is asked for again.
    fn retarget(self, context: ProgramContext) {
        let address = context.address();
        self.last_seen.set_value(address);
        self.context.set(context.clone());
        self.closed.set(false);
        self.table.show(context, address);
    }
}

thread_local! {
    static OPEN: RefCell<HashMap<WindowKey, Window>> = RefCell::new(HashMap::new());
}

fn dialog_key((source, targets_only): WindowKey) -> String {
    format!("references:{source}:{targets_only}")
}

/// Opens the References window for the selection in `context`.
///
/// A window that is already open is pointed at the new address and raised. When `targets_only` is
/// true, the window lists only what the address refers to. Follow target uses this when there are
/// several targets.
pub fn open(app: App, context: ProgramContext, targets_only: bool, here: Option<WindowHandle>) {
    let _ = here;
    let key = (context.source, targets_only);
    let open = OPEN.with_borrow(|o| o.get(&key).copied());
    if let Some(window) = open
        && let Some(handle) = app.dialogs.get(&dialog_key(key))
    {
        window.retarget(context);
        handle.focus();
        return;
    }
    let title = format!(
        "{}: {}",
        if targets_only {
            "Follow target"
        } else {
            "References"
        },
        context.program.name
    );
    let options = crate::widgets::window::options(title.clone())
        .with_size(800., 540.)
        .with_min_size(600., 300.);
    let opened = app.dialogs.open(dialog_key(key), options, move || {
        let context = context.clone();
        let title = title.clone();
        view! { References(context = context, targets_only = targets_only, title = title) }
    });
    if opened.is_none() {
        log::warn!(target: "kirin::ui", "Could not open references: no window registry");
    }
}

#[component]
fn References(context: ProgramContext, targets_only: bool, title: String) -> impl IntoView {
    let app = App::get();
    let handle = use_window();
    let key = (context.source, targets_only);
    let table = ReferenceTable::new(targets_only, false);
    let address = context.address();
    let window = Window {
        context: RwSignal::new_local(context.clone()),
        table,
        last_seen: StoredValue::new_local(address),
        closed: RwSignal::new_local(false),
    };
    OPEN.with_borrow_mut(|o| o.insert(key, window));
    on_cleanup_local(move || {
        OPEN.with_borrow_mut(|o| o.remove(&key));
    });
    let follow = RwSignal::new_local(false);
    table.show(context, address);
    // Follows the program view's latest program, and its selection while Follow selection is on.
    let sync = RenderEffect::new(move |_| {
        let source = key.0;
        let (image, space) = window
            .context
            .with_untracked(|c| (c.program.image.clone(), c.program.address_space.clone()));
        let current = app.hub.contexts.with(|c| {
            c.get(&source)
                .filter(|c| c.program.image == image && c.program.address_space == space)
                .cloned()
        });
        let following = follow.get();
        // Knowledge edits rebuild the rows too.
        app.hub.projects.track();
        window.closed.set(current.is_none());
        if let Some(current) = current {
            let moved = current.address() != window.last_seen.get_value();
            window.last_seen.set_value(current.address());
            let address = if following && moved {
                current.address()
            } else {
                table.shown()
            };
            window.context.set(current.clone());
            table.show(current, address);
        }
    });
    on_cleanup_local(move || drop(sync));
    // Turning Follow selection on shows the view's selection at once.
    let follow_changed = UnsyncCallback::new(move |checked: Checked| {
        let on = checked == Checked::Yes;
        follow.set(on);
        if on {
            let context = window.context.get_untracked();
            let address = context.address();
            table.show(context, address);
        }
    });
    let activate = UnsyncCallback::new(move |address: u64| {
        if window.closed.get_untracked() {
            return;
        }
        window.last_seen.set_value(address);
        let context = window.context.get_untracked();
        let current = app
            .hub
            .contexts
            .with_untracked(|c| c.get(&context.source).cloned());
        if current.is_some_and(|c| {
            c.program.image == context.program.image
                && c.program.address_space == context.program.address_space
                && c.program.regions.iter().any(|r| r.contains(address))
        }) {
            crate::panels::program::navigate(app, context.source, address);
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
    let label = title.clone();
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
                WindowBar(title = label, on_close = UnsyncCallback::new(move |()| close.close()))
                ReferenceTableView(model = table, on_activate = activate, note = note) {
                    Tooltip {
                        TooltipTrigger {
                            row(class = "kirin-follow") {
                                Checkbox(
                                    checked = Binding::controlled(
                                        Signal::derive_local(move || if follow.get() { Checked::Yes } else { Checked::No }),
                                        move |state: Checked| follow_changed.run(state),
                                    ),
                                    a11y:label = "Follow selection"
                                )
                                text(
                                    on:click = move |_| follow_changed.run(if follow.get_untracked() { Checked::No } else { Checked::Yes })
                                ) {"Follow selection"}
                            }
                        }
                        TooltipContent {"Show references for the program view's selection"}
                    }
                }
            }
        }
    }
}
