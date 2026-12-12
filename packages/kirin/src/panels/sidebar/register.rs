//! Registration of the sidebar panel kinds and their commands.
//!
//! This module also shows references for other panels.

use kirin_app::commands;
use std::rc::Rc;

use crate::state::App;
use crate::state::commands::{CommandState, Invocation};
use crate::state::hub::WindowKey;
use crate::state::panels::KindSpec;
use crate::widgets::source_menu::SourceMenuItemsProps;
use kirin_app::navigation::{Binding, PanelId};
use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;

use crate::panels::sidebar::companion::{Companion, REFERENCES, Role};
use crate::panels::sidebar::panel::CompanionPanelProps;

/// Registers the Inventory, Context, and References panel kinds.
///
/// Also registers commands that show those panels, along with the Strings and References commands.
///
/// `main` calls this once at startup, after the program and decompiler panels are registered.
pub fn register() {
    let app = App::get();
    for role in [Role::Inventory, Role::Context, Role::References] {
        app.panels.register_kind(role.kind(), kind(role));
    }
    for (id, role) in [
        (&commands::INVENTORY, Role::Inventory),
        (&commands::CONTEXT, Role::Context),
        (&commands::REFERENCES_PANEL, Role::References),
    ] {
        app.commands.register(id, move |invocation| {
            add_panel(role, invocation.window);
        });
    }
    app.commands.register_with_state(
        &commands::STRINGS,
        move |invocation| {
            if let Some(context) = app.hub.active_context(invocation.window) {
                crate::windows::strings::open(context);
            }
        },
        move |invocation| availability(invocation),
    );
    app.commands.register_with_state(
        &commands::REFERENCES,
        move |invocation| {
            reveal_references(invocation.window);
        },
        move |invocation| availability(invocation),
    );
}

/// Shows the references to `address` in the program of program view `source`.
///
/// The selection of the view does not move, so that panels that follow it, such as the decompiler,
/// stay where they are. The References panel lists the references to `address` until the selection
/// moves.
pub fn show_references(source: PanelId, address: u64) {
    let app = App::get();
    let Some(context) = app.hub.contexts.with_untracked(|c| c.get(&source).cloned()) else {
        return;
    };
    let Some(window) = app.hub.window_of(source) else {
        return;
    };
    let companion = Companion::get(reveal_references(window));
    if let Some(companion) = companion
        && let Some(references) = companion.references
    {
        references.hold(companion.bound, &context, address);
    }
}

/// Shows the References panel of main window `window`, following its program view, and returns
/// its id.
///
/// If the window has no References panel, one is opened in a new detached window, which the user
/// can dock.
fn reveal_references(window: WindowKey) -> PanelId {
    let found = crate::workspace::shell::panels_of(window, REFERENCES)
        .into_iter()
        .next();
    let id = match found {
        Some(id) => {
            if let Some(companion) = Companion::get(id) {
                companion.bound.set_linked(true);
            }
            id
        }
        None => {
            let id = kirin_app::identity::allocate();
            let companion = Companion::insert(id, Role::References, Binding::FollowActive);
            companion.bound.window.set(Some(window));
            crate::workspace::detached::open_panel(window, id);
            id
        }
    };
    crate::workspace::shell::show_panel(id);
    id
}

/// Returns whether Strings and References can run. Both need a program view.
fn availability(invocation: &Invocation) -> CommandState {
    let app = App::get();
    let open = app.hub.sources.with(|s| {
        s.last_active
            .get(&invocation.window)
            .is_some_and(|source| app.hub.contexts.with(|c| c.contains_key(source)))
    });
    if open {
        CommandState::READY
    } else {
        CommandState::disabled(tr!("open-program-first"))
    }
}

/// Adds a new panel of `role` to `window` that follows its active program view.
pub fn add_panel(role: Role, window: WindowKey) -> PanelId {
    let id = kirin_app::identity::allocate();
    let companion = Companion::insert(id, role, Binding::FollowActive);
    companion.bound.window.set(Some(window));
    crate::workspace::shell::add_panel(window, id);
    crate::workspace::shell::show_panel(id);
    id
}

fn kind(role: Role) -> KindSpec {
    KindSpec {
        title: Rc::new(move |_| role.title()),
        tooltip: Rc::new(|_| None),
        view: Rc::new(|id| AnyView::new(view! { CompanionPanel(id = id) })),
        menu: Some(Rc::new(move |id| {
            let Some(companion) = Companion::get(id) else {
                return AnyView::new(());
            };
            let bound = companion.bound;
            AnyView::new(view! {
                SourceMenuItems(
                    state = Signal::derive_local(move || bound.source_state()),
                    on_change = UnsyncCallback::new(move |mode| bound.apply(mode))
                )
            })
        })),
        save: Rc::new(move |id| Companion::get(id).map(Companion::save)),
        restore: Rc::new(move |id, value| {
            Companion::restore(id, role, &value);
            Ok(())
        }),
        placed: Some(Rc::new(move |id, window| {
            if let Some(companion) = Companion::get(id) {
                companion.bound.window.set(Some(window));
            }
        })),
    }
}
