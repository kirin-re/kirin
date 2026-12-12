//! Connects the graph to the program view.
//!
//! Requests from the graph become navigation and selection in the view, and the graph's camera is
//! stored in the view's history and session.

use crate::state::App;
use std::rc::Rc;

use crate::panels::program::graph::{Camera, GraphViewProps, Request};
use crate::state::reactive::Shared;
use crate::widgets::dialogs::{Anchor, Rect};
use kirin_app::navigation::Navigation;
use zgui::prelude::*;

use crate::panels::program::Boxed;
use crate::panels::program::linear::hover;
use crate::panels::program::menu::ListingMenuProps;
use crate::panels::program::model::ProgramModel;

/// Returns the camera a navigation entry holds.
pub fn camera_of(navigation: &Navigation) -> Camera {
    let viewport = &navigation.current.viewport;
    Camera {
        center: viewport.graph_center,
        scale: viewport.graph_scale,
        function: viewport.graph_function,
    }
}

/// Writes the graph's camera into `navigation`, for history and the session.
pub fn write_camera(model: ProgramModel, navigation: &mut Navigation) {
    let camera = model.camera.get_untracked();
    let viewport = &mut navigation.current.viewport;
    viewport.graph_center = camera.center;
    viewport.graph_scale = camera.scale;
    viewport.graph_function = camera.function;
}

/// Moves the graph's camera to `camera`, for example when going back in history or restoring the
/// session.
pub fn set_camera(model: ProgramModel, camera: Camera) {
    if model.camera.get_untracked() != camera {
        model.camera.set(camera);
    }
    model.graph.set_camera(camera);
}

/// Shows the graph presentation of the cursor's function.
#[component]
pub fn GraphPresentation(model: ProgramModel) -> impl IntoView {
    let app = App::get();
    // Forms open below the cursor's row, else near the top of the surface while it is off screen.
    if let Some(root) = model.root.get_value() {
        crate::widgets::dialogs::provide_anchor(root, move || {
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
    view! {
        GraphView(
            state = model.graph,
            program = program,
            knowledge = knowledge,
            selection = selection,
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
