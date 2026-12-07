//! The Types window, one for each program.
//!
//! Types can be edited as a layout, with fields at offsets, a layout bar and enumeration members,
//! or as C text.

mod bar;
mod body;
mod c_view;
mod frame;
mod grid;
mod header;
mod import;
mod model;
mod numbers;
mod sidebar;
mod truncate;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use crate::state::App;
use kirin_app::context::ProgramContext;
use kirin_core::types::TypeId;
use zgui::prelude::*;

use self::frame::TypesFrameProps;
pub(crate) use self::model::Model;
use crate::widgets::type_input::TypeSource;
use crate::windows::types::NewKind;

/// A request made of a window before it was built.
#[derive(Clone, Copy)]
enum Request {
    Select(TypeId),
    Create(NewKind),
}

/// The state of a program's window, and the requests it has not yet applied.
///
/// It holds the context the window was opened for, and its model while it is built.
struct Entry {
    context: ProgramContext,
    pending: Vec<Request>,
    model: Option<Model>,
}

thread_local! {
    static WINDOWS: RefCell<HashMap<String, Entry>> = RefCell::new(HashMap::new());
}

fn key(image: &str) -> String {
    format!("types:{image}")
}

/// Opens or raises the Types window of `context`'s program, on `select` when given.
pub fn open(app: App, context: ProgramContext, select: Option<TypeId>) {
    request(app, context, select.map(Request::Select));
}

/// Opens the program's Types window and creates a type of `kind` in it.
pub fn create(app: App, context: ProgramContext, kind: NewKind) {
    request(app, context, Some(Request::Create(kind)));
}

fn request(app: App, context: ProgramContext, request: Option<Request>) {
    let image = context.program.image.clone();
    let open = app.dialogs.get(&key(&image)).is_some();
    let model = WINDOWS.with(|w| {
        let mut windows = w.borrow_mut();
        let entry = windows.entry(image.clone()).or_insert_with(|| Entry {
            context: context.clone(),
            pending: Vec::new(),
            model: None,
        });
        match entry.model.filter(|_| open) {
            Some(model) => Some(model),
            None => {
                entry.pending.extend(request);
                None
            }
        }
    });
    if let (Some(model), Some(request)) = (model, request) {
        apply(model, request);
    }
    let title = format!("Types: {}", context.program.name);
    let options = crate::widgets::window::options(title)
        .with_size(1020.0, 640.0)
        .with_min_size(640.0, 400.0);
    let view_image = image.clone();
    if app
        .dialogs
        .open(key(&image), options, move || {
            let image = view_image.clone();
            view! { TypesWindow(image = image) }
        })
        .is_none()
    {
        log::warn!(target: "kirin::ui", "Could not open the Types window: no window registry yet");
        WINDOWS.with(|w| w.borrow_mut().remove(&image));
    }
}

fn apply(model: Model, request: Request) {
    match request {
        Request::Select(id) => model.select(Some(id)),
        Request::Create(kind) => model.create(kind),
    }
}

/// Creates the window's content.
///
/// It builds the model, applies what was asked before the model existed, and forgets the model
/// when the window goes away.
#[component]
fn TypesWindow(image: String) -> impl IntoView {
    let app = App::get();
    let entry = WINDOWS.with(|w| {
        w.borrow_mut()
            .get_mut(&image)
            .map(|e| (e.context.clone(), std::mem::take(&mut e.pending)))
    });
    let Some((context, pending)) = entry else {
        return AnyView::new(());
    };
    let model = Model::new(app, context);
    model.window.set_value(try_use_window());
    WINDOWS.with(|w| {
        if let Some(entry) = w.borrow_mut().get_mut(&image) {
            entry.model = Some(model);
        }
    });
    let first = pending.iter().rev().find_map(|r| match r {
        Request::Select(id) => Some(*id),
        Request::Create(_) => None,
    });
    let first = first.or_else(|| {
        model
            .sorted
            .with_untracked(|s| s.first().map(|(id, _)| *id))
    });
    model.select(first);
    for request in pending {
        if let Request::Create(kind) = request {
            apply(model, Request::Create(kind));
        }
    }
    {
        let image = image.clone();
        on_cleanup_local(move || {
            WINDOWS.with(|w| w.borrow_mut().remove(&image));
        });
    }
    AnyView::new(view! { TypesFrame(model = model) })
}

impl Model {
    /// Returns the types that type fields offer: the window's table as it is when the user types.
    pub(crate) fn type_source(self) -> TypeSource {
        Rc::new(move || {
            self.table
                .try_with_untracked(|t| Arc::clone(&t.0))
                .unwrap_or_default()
        })
    }
}
