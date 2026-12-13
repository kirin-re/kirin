//! Types panel of a program.
//!
//! The panel edits a type either as C text or as a layout of fields at offsets, a layout bar, and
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

use std::rc::Rc;
use std::sync::Arc;

use kirin_app::context::ProgramContext;
use kirin_core::types::TypeId;
use zgui::prelude::*;

use self::frame::TypesFrameProps;
use self::grid::Key;
pub(crate) use self::model::Model;
use self::model::View;
use crate::panels::bound::{self, Bound, ImageModel, Kind};
use crate::panels::types::NewKind;
use crate::state::panels::{PanelKind, Placement};
use crate::widgets::type_input::TypeSource;

/// Change requested of the Types panel.
#[derive(Clone, Copy)]
enum Request {
    Select(TypeId),
    /// Selects the type and puts the cursor on its member at the given position.
    Field(TypeId, usize),
    Create(NewKind),
}

/// State of a Types panel. It is kept while the view of the panel is rebuilt.
#[derive(Clone, Copy)]
pub struct Types(ImageModel<Model>);

impl Types {
    /// Creates the state of a Types panel that edits the types of the program of `bound`.
    ///
    /// A new model selects the first type in the list. The model is built from the first program
    /// of an image that the panel shows. It reloads the types when the knowledge changes.
    pub fn new(bound: Bound) -> Self {
        let build = |context| {
            let model = Model::new(context);
            model.select(
                model
                    .sorted
                    .with_untracked(|s| s.first().map(|(id, _)| *id)),
            );
            model
        };
        Self(ImageModel::new(bound, build, |_, _| {}))
    }
}

/// Kind of the Types panel.
pub const KIND: PanelKind = "types";

/// Returns the description of the Types panel kind.
pub fn kind() -> Kind<Types> {
    Kind {
        id: KIND,
        title: Rc::new(|| tr!("panel-types")),
        placement: Placement::Detached(1020.0, 640.0),
        create: Rc::new(|_, bound| Types::new(bound)),
        view: Rc::new(|types, bound| {
            AnyView::new(view! { TypesView(types = types, bound = bound) })
        }),
        state: None,
    }
}

/// Shows the Types panel of the program of `context`, and selects `select` if given.
pub fn open(context: ProgramContext, select: Option<TypeId>) {
    request(context, select.map(Request::Select));
}

/// Shows the Types panel of the program of `context` at a field.
///
/// The panel selects `owner` and shows its layout with the cursor on the member at `index`.
pub fn open_field(context: ProgramContext, owner: TypeId, index: usize) {
    request(context, Some(Request::Field(owner, index)));
}

/// Shows the Types panel of the program of `context` and creates a type of `kind` in it.
pub fn create(context: ProgramContext, kind: NewKind) {
    request(context, Some(Request::Create(kind)));
}

/// Shows the Types panel of the program of `context` and applies `request` once the panel edits
/// that program.
fn request(context: ProgramContext, request: Option<Request>) {
    let Some(panel) = bound::show_for(&kind(), &context) else {
        return;
    };
    if let Some(request) = request {
        panel
            .model
            .0
            .request(&context.program.image, move |model| apply(model, request));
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

#[component]
fn TypesView(types: Types, bound: Bound) -> impl IntoView {
    move || {
        types
            .0
            .current
            .get()
            .map(|model| AnyView::new(view! { TypesFrame(model = model, bound = bound) }))
            .unwrap_or_else(|| AnyView::new(()))
    }
}

impl Model {
    /// Returns a source of the type names that type fields offer.
    ///
    /// The source reads the table of the panel on each lookup, so a type created after the field
    /// was built is offered too.
    pub(crate) fn type_source(self) -> TypeSource {
        Rc::new(move || {
            self.table
                .try_with_untracked(|t| Arc::clone(&t.0))
                .unwrap_or_default()
        })
    }
}
