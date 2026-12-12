//! Types window of each program.
//!
//! The window edits a type either as C text or as a layout of fields at offsets, a layout bar, and
//! enumeration members.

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
use self::grid::Key;
pub(crate) use self::model::Model;
use self::model::View;
use crate::widgets::type_input::TypeSource;
use crate::windows::types::NewKind;

/// Change requested of the Types window of a program.
#[derive(Clone, Copy)]
enum Request {
    Select(TypeId),
    /// Selects the type and puts the cursor on its member at the given position.
    Field(TypeId, usize),
    Create(NewKind),
}

/// Types window of one program from the first request for it until the window closes.
///
/// Requests received before the window has built its model are stored in `pending`.
struct Entry {
    context: ProgramContext,
    pending: Vec<Request>,
    model: Option<Model>,
}

thread_local! {
    static WINDOWS: RefCell<HashMap<String, Entry>> = RefCell::new(HashMap::new());
}

/// Returns the dialog registry key of the Types window for the program `image`.
fn key(image: &str) -> String {
    format!("types:{image}")
}

/// Opens or raises the Types window of the program of `context`, and selects `select` if given.
pub fn open(context: ProgramContext, select: Option<TypeId>) {
    request(context, select.map(Request::Select));
}

/// Opens or raises the Types window of the program of `context` at a field.
///
/// The window selects `owner` and shows its layout with the cursor on the member at `index`.
pub fn open_field(context: ProgramContext, owner: TypeId, index: usize) {
    request(context, Some(Request::Field(owner, index)));
}

/// Opens the Types window of the program and creates a type of `kind` in it.
pub fn create(context: ProgramContext, kind: NewKind) {
    request(context, Some(Request::Create(kind)));
}

/// Opens the Types window of the program and applies `request` once the window has its model.
///
/// If the window is already open with its model built, `request` is applied at once.
fn request(context: ProgramContext, request: Option<Request>) {
    let app = App::get();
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
    let title = tr!("types-title", program = context.program.name.as_str());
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
        Request::Field(id, index) => {
            model.select(Some(id));
            model.show(View::Layout);
            model.select_cell(Key::Item(index), None, false, false);
        }
        Request::Create(kind) => model.create(kind),
    }
}

/// Creates the content of the Types window.
///
/// Builds the model and applies the requests that arrived before it. The window selects the last
/// requested type or field, or the first type in the list if nothing was requested. The model is forgotten
/// when the window closes.
#[component]
fn TypesWindow(image: String) -> impl IntoView {
    let entry = WINDOWS.with(|w| {
        w.borrow_mut()
            .get_mut(&image)
            .map(|e| (e.context.clone(), std::mem::take(&mut e.pending)))
    });
    let Some((context, pending)) = entry else {
        return AnyView::new(());
    };
    let model = Model::new(context);
    model.window.set_value(try_use_window());
    WINDOWS.with(|w| {
        if let Some(entry) = w.borrow_mut().get_mut(&image) {
            entry.model = Some(model);
        }
    });
    let last = pending
        .iter()
        .rev()
        .find(|r| !matches!(r, Request::Create(_)))
        .copied();
    match last {
        Some(request) => apply(model, request),
        None => model.select(
            model
                .sorted
                .with_untracked(|s| s.first().map(|(id, _)| *id)),
        ),
    }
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
    /// Returns a source of the type names that type fields offer.
    ///
    /// The source reads the table of the window on each lookup, so a type created after the field
    /// was built is offered too.
    pub(crate) fn type_source(self) -> TypeSource {
        Rc::new(move || {
            self.table
                .try_with_untracked(|t| Arc::clone(&t.0))
                .unwrap_or_default()
        })
    }
}
