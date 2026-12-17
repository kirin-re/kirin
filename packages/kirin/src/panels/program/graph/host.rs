//! Connection between the graph and its program view.
//!
//! Turns graph requests into navigation and selection updates in the program view, and stores
//! the graph camera in the view's navigation history and session.

use crate::state::App;
use std::rc::Rc;

use crate::panels::program::graph::{Camera, GraphSource, GraphViewProps, Request};
use crate::state::reactive::Shared;
use crate::widgets::popover::{Anchor, Rect};
use kirin_app::navigation::Navigation;
use zgui::prelude::*;

use crate::panels::program::Boxed;
use crate::panels::program::linear::hover;
use crate::panels::program::menu::ListingMenuProps;
use crate::panels::program::model::ProgramModel;

impl ProgramModel {
    /// Copies the graph camera into the viewport of `navigation`. The history and session store
    /// that viewport.
    pub fn write_camera(self, navigation: &mut Navigation) {
        let camera = self.camera.get_untracked();
        let viewport = &mut navigation.current.viewport;
        viewport.graph_center = camera.center;
        viewport.graph_scale = camera.scale;
        viewport.graph_function = camera.function;
    }

    /// Moves the graph camera to `camera` (e.g. when going back in history or restoring the
    /// session).
    pub fn set_camera(self, camera: Camera) {
        if self.camera.get_untracked() != camera {
            self.camera.set(camera);
        }
        self.graph.set_camera(camera);
    }
}

/// Shows the graph of the function at the cursor.
#[component]
pub fn GraphPresentation(model: ProgramModel) -> impl IntoView {
    let app = App::get();
    // Forms open below the cursor row, or near the top of the surface when that row is off screen.
    if let Some(root) = model.root.get_value() {
        crate::widgets::popover::provide_anchor(root, move || {
            let (surface, row) = model.graph.cursor_row(model.selected_address());
            let area = Rect::of(surface?)?;
            Some(match row {
                Some([x, y, width, height]) => Anchor::Item(Rect {
                    x: area.x + x,
                    y: area.y + y,
                    width,
                    height,
                }),
                None => Anchor::Area(area),
            })
        });
    }
    let timers = Timers::current();
    let program = Signal::derive_local(move || model.program.get());
    let knowledge = Signal::derive_local(move || {
        let image = model.program.with(|p| p.image.clone());
        app.hub.knowledge(&image).map(Shared::new)
    });
    let selection = Signal::derive_local(move || model.selection.get());
    let pcode = Signal::derive_local(move || {
        if model.representation.get() != kirin_app::pcode::Representation::Pcode {
            return None;
        }
        let program = model.program.get();
        app.hub.pcode_for(&program.image, program.revision)
    });
    let requests = Rc::new(move |request: Request| match request {
        Request::Select(address) => model.select_address(address),
        Request::Extend(address) => model.extend_selection(address),
        Request::SelectBlock(address) => model.select_block(address),
        Request::Navigate(address) => {
            model.focus();
            model.navigate(address);
        }
        Request::Follow(address) => model.follow_at(address),
        Request::Hover { target, bounds } => hover::start(
            model,
            timers.clone(),
            target,
            false,
            (
                bounds.origin.x.0,
                bounds.origin.y.0,
                bounds.size.width.0,
                bounds.size.height.0,
            ),
        ),
        Request::Focus => model.focus(),
    });
    let row_menu = Rc::new(move |address: u64| {
        view! { ListingMenu(model = model, address = Some(address)) }.boxed()
    });
    let source = GraphSource {
        program,
        knowledge,
        selection,
        pcode,
    };
    view! {
        GraphView(
            state = model.graph,
            source = source,
            requests = requests,
            row_menu = row_menu,
            on_camera_changed = Some(Rc::new(move |camera| {
                if model.camera.get_untracked() != camera {
                    model.camera.set(camera);
                }
            }) as Rc<dyn Fn(Camera)>)
        )
    }
}
