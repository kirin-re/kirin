//! Registers the sidebar panel kinds and their commands, and shows references for other panels.

use std::rc::Rc;

use crate::state::App;
use crate::state::commands::{CommandState, Invocation};
use crate::state::hub::WindowKey;
use crate::state::panels::KindSpec;
use crate::widgets::source_menu::SourceMenuItemsProps;
use crate::workspace::shell::Placement;
use kirin_app::context::ProgramContext;
use kirin_app::navigation::{Binding, PanelId};
use kirin_core::Selection;
use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;

use crate::panels::sidebar::companion::{Companion, REFERENCES, Role};
use crate::panels::sidebar::panel::CompanionPanelProps;

pub fn register(app: App) {
    for role in [Role::Inventory, Role::Context, Role::References] {
        app.panels.register_kind(role.kind(), kind(app, role));
    }
    for (id, role, placement) in [
        ("kirin.inventory", Role::Inventory, Placement::Left),
        ("kirin.context", Role::Context, Placement::Right),
        ("kirin.references-panel", Role::References, Placement::Right),
    ] {
        app.commands.register(id, move |invocation| {
            add_panel(app, role, invocation.window, placement);
        });
    }
    app.commands.register_with_state(
        "kirin.strings",
        move |invocation| {
            if let Some(context) = app.hub.active_context(invocation.window) {
                crate::windows::strings::open(app, context);
            }
        },
        move |invocation| availability(app, invocation),
    );
    app.commands.register_with_state(
        "kirin.references",
        move |invocation| reveal_references(app, invocation.window),
        move |invocation| availability(app, invocation),
    );
}

/// Shows the references to `address` in program view `source`.
///
/// If the view's selection does not include `address`, it selects it first, the same as the view's
/// own Show references… item does. The References panel then lists the selection's references.
pub fn show_references(app: App, source: PanelId, address: u64) {
    let Some(context) = app.hub.contexts.with_untracked(|c| c.get(&source).cloned()) else {
        return;
    };
    if context.address() != address {
        let location = context.program.location(address);
        crate::panels::program::select(app, source, Selection::Object(location));
    }
    if let Some(window) = app.hub.window_of(source) {
        reveal_references(app, window);
    }
}

/// Opens the window listing only the targets, for a Follow target with several.
pub fn show_targets(app: App, context: ProgramContext) {
    crate::windows::targets::open(app, context);
}

/// Shows the References panel of main window `window`, following its program view.
///
/// A window without a References panel gets one in a new detached window, which the user can dock.
fn reveal_references(app: App, window: WindowKey) {
    let found = crate::workspace::shell::panels_of(window, REFERENCES)
        .into_iter()
        .next();
    let id = match found {
        Some(id) => {
            if let Some(companion) = Companion::get(app, id) {
                companion.bound.set_linked(true);
            }
            id
        }
        None => {
            let id = kirin_app::identity::allocate();
            let companion = Companion::insert(app, id, Role::References, Binding::FollowActive);
            companion.bound.window.set(Some(window));
            crate::workspace::detached::open_panel(window, id);
            id
        }
    };
    crate::workspace::shell::show_panel(id);
}

/// Returns whether Strings and References can run. Both need a program view.
fn availability(app: App, invocation: &Invocation) -> CommandState {
    let open = app.hub.sources.with(|s| {
        s.last_active
            .get(&invocation.window)
            .is_some_and(|source| app.hub.contexts.with(|c| c.contains_key(source)))
    });
    if open {
        CommandState::READY
    } else {
        CommandState::disabled("Open a program first")
    }
}

/// Adds a new panel of `role` to `window`, following its active program view.
pub fn add_panel(app: App, role: Role, window: WindowKey, placement: Placement) -> PanelId {
    let id = kirin_app::identity::allocate();
    let companion = Companion::insert(app, id, role, Binding::FollowActive);
    companion.bound.window.set(Some(window));
    crate::workspace::shell::add_panel(window, id, placement);
    crate::workspace::shell::show_panel(id);
    id
}

fn kind(app: App, role: Role) -> KindSpec {
    KindSpec {
        title: Rc::new(move |_| role.title().to_owned()),
        tooltip: Rc::new(|_| None),
        view: Rc::new(|id| AnyView::new(view! { CompanionPanel(id = id) })),
        menu: Some(Rc::new(move |id| {
            let Some(companion) = Companion::get(app, id) else {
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
        save: Rc::new(move |id| Companion::get(app, id).map(Companion::save)),
        restore: Rc::new(move |id, value| {
            Companion::restore(app, id, role, &value);
            Ok(())
        }),
        placed: Some(Rc::new(move |id, window| {
            if let Some(companion) = Companion::get(app, id) {
                companion.bound.window.set(Some(window));
            }
        })),
    }
}
