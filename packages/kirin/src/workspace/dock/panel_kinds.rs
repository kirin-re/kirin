//! Panel kinds of the workspace and saving and restoring panels.
//!
//! The welcome panel shows the welcome screen in layouts that include one. A working panel replaces
//! a panel that could not be restored (e.g. a program view whose file is gone). The
//! placeholder retains the saved state of that panel so that a later session can try again.
//!
//! A saved panel of a kind that this build does not know is restored as a placeholder that keeps
//! the saved state unchanged.

use std::rc::Rc;

use crate::state::App;
use crate::state::panels::KindSpec;
use kirin_app::identity;
use kirin_app::navigation::PanelId;
use zgui::prelude::*;

use crate::Boxed;

use crate::workspace::session::PanelRecord;

/// Kind of the program view panel.
pub const PROGRAM: &str = crate::panels::program::KIND;
pub const WELCOME: &str = "kirin.welcome";
pub const WORKING: &str = "kirin.working-panel";
pub const DECOMPILER: &str = crate::panels::decompiler::KIND;

/// Panel that replaces one that could not be restored.
#[derive(Clone)]
struct Working {
    title: String,
    content: String,
    /// Record of the panel that this panel replaces. It is set only when that panel failed to
    /// restore so that `save` can write it back unchanged.
    saved: Option<PanelRecord>,
}

/// Registers the welcome and working panel kinds with the panel store.
pub fn register() {
    let app = App::get();
    app.panels.register_kind(
        WELCOME,
        KindSpec {
            title: Rc::new(|_| tr!("panel-welcome")),
            tooltip: Rc::new(|_| None),
            view: Rc::new(crate::workspace::welcome::panel_view),
            menu: None,
            save: Rc::new(|id| Some(serde_json::json!({ "version": 1, "id": id }))),
            restore: Rc::new(move |id, _| {
                App::get().panels.insert(id, WELCOME, || ());
                Ok(())
            }),
            placement: crate::state::panels::Placement::Docked,
            requires_open_project: false,
            placed: None,
        },
    );
    app.panels.register_kind(
        WORKING,
        KindSpec {
            title: Rc::new(move |id| {
                App::get()
                    .panels
                    .get::<Working>(id)
                    .map_or_else(|| tr!("workspace-recovered-panel"), |w| w.title)
            }),
            tooltip: Rc::new(|_| None),
            view: Rc::new(move |id| {
                let content = App::get()
                    .panels
                    .get::<Working>(id)
                    .map(|w| w.content)
                    .unwrap_or_default();
                view! { text(class = "kirin-working-panel") {{content}} }.boxed()
            }),
            menu: None,
            save: Rc::new(move |id| {
                let working = App::get().panels.get::<Working>(id)?;
                Some(serde_json::json!({
                    "version": 1,
                    "id": id,
                    "title": working.title,
                    "content": working.content,
                }))
            }),
            restore: Rc::new(move |id, value| {
                let title = value["title"]
                    .as_str()
                    .map_or_else(|| tr!("workspace-recovered-panel"), str::to_owned);
                let content = value["content"]
                    .as_str()
                    .map_or_else(|| tr!("workspace-panel-state-unreadable"), str::to_owned);
                App::get().panels.insert(id, WORKING, || Working {
                    title,
                    content,
                    saved: None,
                });
                Ok(())
            }),
            placement: crate::state::panels::Placement::Docked,
            requires_open_project: false,
            placed: None,
        },
    );
}

/// Returns the kind and saved state of a panel for the session file, or `None` if the panel has no
/// model.
///
/// A placeholder returns the kind and state of the panel that it replaces.
pub fn save(id: PanelId) -> Option<(String, serde_json::Value)> {
    let app = App::get();
    if let Some(unavailable) = App::get()
        .panels
        .get::<crate::panels::unavailable::Unavailable>(id)
    {
        return Some((unavailable.name, unavailable.state));
    }
    if let Some(Working {
        saved: Some(saved), ..
    }) = app.panels.get::<Working>(id)
    {
        return Some((saved.kind, saved.state));
    }
    let kind = app.panels.kind(id)?;
    let spec = app.panels.spec(kind)?;
    Some((kind.to_owned(), (spec.save)(id)?))
}

/// Creates the model of a saved panel.
///
/// The panel is restored as one of the following:
///
/// - An unavailable placeholder, if this build does not register the kind of the panel.
/// - A working panel that shows the error and keeps the saved record, if the `restore` of the kind
///   fails.
pub fn restore(record: PanelRecord) {
    let app = App::get();
    let id = identity::restore(Some(record.id));
    let Some(spec) = app.panels.spec(kind_name(&record.kind)) else {
        crate::panels::unavailable::insert(id, record.kind, record.state);
        return;
    };
    if let Err(error) = (spec.restore)(id, record.state.clone()) {
        let title = if record.kind == PROGRAM {
            tr!("program-unavailable")
        } else {
            tr!("workspace-panel-unavailable", panel = (spec.title)(id))
        };
        app.panels.insert(id, WORKING, || Working {
            title,
            content: error,
            saved: Some(record),
        });
    }
}

/// Re-restores any open unavailable placeholder panels whose saved kind matches `kind` once that
/// kind is registered (for example after extensions finish loading asynchronously at startup).
pub fn restore_unavailable(kind: crate::state::panels::PanelKind) {
    let app = App::get();
    let pending: Vec<PanelRecord> = app
        .panels
        .of_kind(crate::panels::unavailable::KIND)
        .into_iter()
        .filter_map(|id| {
            let placeholder = app
                .panels
                .get::<crate::panels::unavailable::Unavailable>(id)?;
            (placeholder.name == kind).then_some(PanelRecord {
                id,
                kind: placeholder.name,
                state: placeholder.state,
            })
        })
        .collect();
    if pending.is_empty() {
        return;
    }
    let workspaces = crate::workspace::dock::workspaces::Workspaces::get();
    for record in pending {
        let id = record.id;
        restore(record);
        if let Some(frame) = workspaces.frame_of(id) {
            crate::workspace::dock::shell::placed(id, frame.main);
        }
    }
}

/// Returns the `&'static str` that the panel store uses for a saved kind name.
pub(crate) fn kind_name(kind: &str) -> &'static str {
    // Each distinct name is leaked once. This costs little, because a session uses few kinds.
    thread_local! {
        static NAMES: std::cell::RefCell<Vec<&'static str>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    NAMES.with_borrow_mut(|names| {
        if let Some(name) = names.iter().find(|n| **n == kind) {
            return *name;
        }
        let name: &'static str = Box::leak(kind.to_owned().into_boxed_str());
        names.push(name);
        name
    })
}

/// Returns the fallback view a dock shows when the panel store has no model for a panel.
pub fn missing(_id: PanelId) -> AnyView {
    view! { box(class = "kirin-panel-missing") {} }.boxed()
}
