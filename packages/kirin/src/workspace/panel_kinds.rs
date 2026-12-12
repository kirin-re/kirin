//! Panel kinds that belong to the workspace, and saving and restoring panels of any kind.
//!
//! - The welcome panel shows the welcome screen in layouts that keep one.
//! - A working panel stands in for a panel that could not be restored, such as a program view whose
//!   file is gone. It keeps the panel's saved state so that a later session can try again.
//!
//! A saved panel of a kind that this build does not know becomes a placeholder, and its saved state
//! is kept unchanged.

use std::rc::Rc;

use crate::state::App;
use crate::state::panels::KindSpec;
use kirin_app::identity;
use kirin_app::navigation::PanelId;
use zgui::prelude::*;

use crate::Boxed;

use crate::workspace::session::PanelRecord;

/// The kind of program view panels.
pub const PROGRAM: &str = crate::panels::program::KIND;
pub const WELCOME: &str = "kirin.welcome";
pub const WORKING: &str = "kirin.working-panel";
pub const DECOMPILER: &str = crate::panels::decompiler::KIND;
pub const INVENTORY: &str = crate::panels::sidebar::INVENTORY;
pub const CONTEXT: &str = crate::panels::sidebar::CONTEXT;
pub const REFERENCES: &str = crate::panels::sidebar::REFERENCES;

/// A panel standing in for one that could not be restored.
#[derive(Clone)]
struct Working {
    title: String,
    content: String,
    /// The panel it stands in for, saved unchanged.
    saved: Option<PanelRecord>,
}

pub fn register() {
    let app = App::get();
    app.panels.register_kind(
        WELCOME,
        KindSpec {
            title: Rc::new(|_| "Welcome".into()),
            tooltip: Rc::new(|_| None),
            view: Rc::new(|_| crate::workspace::welcome::panel_view()),
            menu: None,
            save: Rc::new(|id| Some(serde_json::json!({ "version": 1, "id": id }))),
            restore: Rc::new(move |id, _| {
                App::get().panels.insert(id, WELCOME, || ());
                Ok(())
            }),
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
                    .map_or_else(|| "Recovered panel".into(), |w| w.title)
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
                    .unwrap_or("Recovered panel")
                    .to_owned();
                let content = value["content"]
                    .as_str()
                    .unwrap_or("Panel state could not be decoded")
                    .to_owned();
                App::get().panels.insert(id, WORKING, || Working {
                    title,
                    content,
                    saved: None,
                });
                Ok(())
            }),
            placed: None,
        },
    );
}

/// Returns a panel's kind and saved state, for the session.
///
/// A placeholder gives back what it stands in for.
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

/// Creates a saved panel's model.
///
/// A kind this build lacks becomes a placeholder. A panel that fails to restore becomes a working
/// panel that says why, keeping its saved state.
pub fn restore(record: PanelRecord) {
    let app = App::get();
    let id = identity::restore(Some(record.id));
    let Some(spec) = app.panels.spec(kind_name(&record.kind)) else {
        crate::panels::unavailable::insert(id, record.kind, record.state);
        return;
    };
    if let Err(error) = (spec.restore)(id, record.state.clone()) {
        let title = if record.kind == PROGRAM {
            "Program unavailable".to_owned()
        } else {
            format!("{} unavailable", (spec.title)(id))
        };
        app.panels.insert(id, WORKING, || Working {
            title,
            content: error,
            saved: Some(record),
        });
    }
}

/// Returns a saved kind's name as the panel store keys kinds (`&'static str`).
///
/// Names are interned, since a session names few kinds.
fn kind_name(kind: &str) -> &'static str {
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

/// Shows what a dock shows for a panel without a model, which closed while its tab was shown.
pub fn missing(_id: PanelId) -> AnyView {
    view! { box(class = "kirin-panel-missing") {} }.boxed()
}
