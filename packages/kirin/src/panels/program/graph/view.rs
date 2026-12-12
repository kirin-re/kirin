//! The graph presentation shows the function at the cursor.

use std::rc::Rc;
use std::sync::Arc;

use crate::state::reactive::Shared;
use kirin_app::knowledge::Knowledge;
use kirin_app::program_view::graph::{Graph, Hit, overview::Rect};
use kirin_core::Selection;
use kirin_core::program::Program;
use zgui::geom::CssPx;
use zgui::prelude::*;
use zgui::reactive::RenderEffect;
use zgui_ui::prelude::*;

use crate::panels::program::graph::block::BlockProps;
use crate::panels::program::graph::camera::{
    Area, Camera, DETAIL_SCALE, LABEL_SCALE, OVERVIEW_SIZE, fit, held, overview_position,
    overview_scale,
};
use crate::panels::program::graph::context::{Ctx, Request, Requests, px};
use crate::panels::program::graph::edge_label::EdgeLabelProps;
use crate::panels::program::graph::layers::Layers;
use crate::panels::program::graph::overview::OverviewProps;
use crate::panels::program::graph::scene::{self, Input, Scene};
use crate::panels::program::graph::state::{CameraAction, GraphKey, GraphState, Laid};
use crate::panels::program::graph::toolbar::ToolbarProps;
use crate::widgets::icons;
use crate::widgets::panel_state::{EmptyStateProps, LoadingProps};

const CSS: &str = include_str!("graph.css");

/// Drops `value` on a worker, since dropping a large graph on the UI thread stalls the UI.
fn retire<T: Send + 'static>(value: T) {
    drop(blocking(move || drop(value)));
}

/// Press on a row, followed while the button is down.
#[derive(Clone, Copy)]
struct RowDrag {
    /// Vertical position of the press in the surface.
    y: f32,
    /// Address at which the selection is anchored.
    anchor: u64,
    /// Address that the selection last reached.
    head: u64,
}

/// Returns a closure that builds the context menu for the address in `menu`, or `None` if no menu
/// is open.
fn menu_items(
    menu: RwSignal<Option<u64>, LocalStorage>,
    row_menu: Rc<dyn Fn(u64) -> AnyView>,
) -> impl Fn() -> Option<AnyView> {
    move || menu.get().map(|address| row_menu(address))
}

/// Returns the address that a part of a block represents.
///
/// A line represents its instruction, and the function comment represents the start of the
/// function. A header represents no address.
fn row_address(laid: &Laid, node: usize, hit: Hit) -> Option<u64> {
    let node = &laid.graph.nodes[node];
    match hit {
        Hit::Header => None,
        Hit::Comment => Some(node.start),
        Hit::Line(line) => Some(laid.program.instructions[node.lines[line].index].address),
    }
}

/// Shows the graph of the function that contains the cursor and lays it out on a worker.
///
/// - `state` is the [`GraphState`] of the program view, which outlives this view.
/// - `program` and `knowledge` are the snapshots to show. The function is laid out again for each
///   new snapshot, and the old graph remains on screen until the new layout is ready.
/// - `selection` is the address selection of the view. Its location is the cursor.
/// - `requests` is called with each request that presses, links, and labels make of the program
///   view.
/// - `row_menu` builds the context menu of the listing for an address. It is opened on a row.
/// - `on_camera_changed` is called on every camera change so that the session can save it. Nothing
///   else displays the camera, so nothing else needs to be notified.
#[component]
pub fn GraphView(
    state: GraphState,
    #[prop(into)] program: Signal<Shared<Program>, LocalStorage>,
    #[prop(into)] knowledge: Signal<Option<Shared<Knowledge>>, LocalStorage>,
    #[prop(into)] selection: Signal<Selection, LocalStorage>,
    requests: Requests,
    row_menu: Rc<dyn Fn(u64) -> AnyView>,
    #[prop(default = None)] on_camera_changed: Option<Rc<dyn Fn(Camera)>>,
) -> impl IntoView {
    install_stylesheet("kirin-graph", CSS);
    crate::panels::program::graph::assembly_style::install();
    // Motions run on the frame clock of this window and stop with the view.
    state.timers.set_value(Timers::current());
    on_cleanup_local(move || {
        state.settle();
        state.end_zoom();
        let _ = state.timers.try_set_value(None);
    });
    let device: Signal<f32, LocalStorage> = match try_use_window() {
        Some(window) => {
            let scale = window.scale();
            Signal::derive_local(move || scale.get().max(0.1))
        }
        None => Signal::stored_local(1.),
    };
    let cursor = Memo::new(move |_| selection.with(|s| s.location().virtual_address));
    let key = Memo::new(move |_| {
        let program = program.get();
        let knowledge = knowledge.get();
        let start = program.function_at(cursor.get())?.start;
        Some(GraphKey::new(
            start,
            &program.0,
            knowledge.as_ref().map(|k| &k.0),
        ))
    });

    // Only one layout runs at a time. The newest request waits for the running layout to end,
    // because a started layout cannot be interrupted.
    let layout = RenderEffect::new(move |_| {
        let Some(wanted) = key.get() else { return };
        if state.busy.get()
            || state
                .laid
                .with(|l| l.as_ref().is_some_and(|l| l.key == wanted))
        {
            return;
        }
        let program = program.get_untracked().0.clone();
        let knowledge = knowledge.get_untracked().map(|k| k.0.clone());
        state.busy.set(true);
        zgui::reactive::spawn_detached(async move {
            let source = program.clone();
            let start = wanted.start;
            let graph = blocking(move || {
                // The job owns its snapshot, so the function stays alive while the layout runs.
                let function = source.function_at(start).expect("requested function");
                Arc::new(Graph::layout_with_knowledge(
                    &source,
                    function,
                    knowledge.as_deref(),
                ))
            })
            .await;
            let _ = state.busy.try_set(false);
            if key.try_get_untracked().flatten().as_ref() != Some(&wanted) {
                retire(graph);
                return;
            }
            let laid = Laid {
                key: wanted,
                graph,
                program,
            };
            // `try_update` returns `None` if the panel closed while the graph was laid out.
            let Some(old) = state.laid.try_update(|l| l.replace(laid)) else {
                return;
            };
            if let Some(old) = old {
                retire(old.graph);
            }
            // The runs of the text selection are keyed by the instruction indices of the old
            // snapshot.
            state.text.clear();
        });
    });
    // The graph of the function is shown even when it was laid out from an older snapshot so that
    // background updates do not blank the view while the new layout runs.
    let current = Memo::new(move |_| {
        let start = key.get()?.start;
        state
            .laid
            .with(|l| l.clone().filter(|l| l.key.start == start))
    });

    let surface = NodeRef::new();
    state.surface.set_value(Some(surface));
    on_cleanup_local(move || {
        let _ = state.surface.try_update_value(|s| {
            if *s == Some(surface) {
                *s = None;
            }
        });
    });
    let content = surface.observe_content_size();
    let measure = RenderEffect::new(move |_| {
        let (size, device) = (content.get(), device.get());
        let size = [size.width.0 / device, size.height.0 / device];
        if state.size.get_untracked() != size {
            state.size.set(size);
        }
    });

    // Camera moves that were requested before the graph or the size of the surface was known are
    // applied here.
    let aim = RenderEffect::new(move |_| {
        let laid = state.laid.get();
        let Some(laid) = laid.filter(|l| key.get().as_ref() == Some(&l.key)) else {
            return;
        };
        let size = state.size.get();
        let (fit_pending, pending) = (state.fit_pending.get(), state.pending.get());
        if size[0] <= 0. || size[1] <= 0. {
            return;
        }
        let overview = state.overview.get_untracked();
        let overview = overview
            .visible
            .then(|| overview_position(overview.position, size));
        let cursor = cursor.get_untracked();
        let graph = &laid.graph;
        let mut camera = state.camera.get_untracked();
        let center = |camera: &mut Camera| {
            if let Some(node) = graph.node_at(cursor) {
                camera.center = node.center();
            }
        };
        let fitted =
            |camera: &mut Camera| (camera.center, camera.scale) = fit(graph, size, overview);
        if fit_pending {
            state.fit_pending.set(false);
            fitted(&mut camera);
        } else if let Some(action) = pending {
            state.pending.set(None);
            match action {
                CameraAction::Center => center(&mut camera),
                CameraAction::Reveal => {
                    camera.center = graph.reveal_instruction(
                        &laid.program,
                        cursor,
                        camera.center,
                        camera.zoom(),
                        size,
                    );
                }
                CameraAction::Present if camera.function != Some(laid.key.start) => {
                    fitted(&mut camera)
                }
                CameraAction::Present => {
                    let scale = camera.zoom();
                    let shown = graph.node_at(cursor).is_none_or(|node| {
                        let c = node.center();
                        (c[0] - camera.center[0]).abs() * scale < size[0] / 2.
                            && (c[1] - camera.center[1]).abs() * scale < size[1] / 2.
                    });
                    if !shown {
                        center(&mut camera);
                    }
                }
            }
        }
        if camera.center == [0., 0.] {
            center(&mut camera);
        }
        camera.function = Some(laid.key.start);
        if camera != state.camera.get_untracked() {
            state.camera.set(camera);
        }
    });
    let saved = on_camera_changed.map(|changed| {
        RenderEffect::new(move |seen: Option<()>| {
            let camera = state.camera.get();
            if seen.is_some() {
                changed(camera);
            }
        })
    });

    // Blocks, labels, and painted marks are laid out at `scale`. The zoom of the camera then scales
    // them by `ratio`.
    let scale = state.laid_out_zoom;
    let ratio = Memo::new(move |_| state.camera.with(Camera::zoom) / scale.get());
    let corner = Memo::new(move |_| {
        state
            .camera
            .with(|c| c.corner(state.size.get(), device.get()))
    });
    let visible = move || {
        let (c, s, r) = (corner.get(), state.size.get(), ratio.get());
        [c[0] / r, c[1] / r, (c[0] + s[0]) / r, (c[1] + s[1]) / r]
    };
    let detailed = Memo::new(move |_| scale.get() >= DETAIL_SCALE);
    // Painted marks extend a screen beyond the view, and mounted blocks and labels extend half a
    // screen.
    let painted = Memo::new(move |previous: Option<&(f32, Area)>| {
        let scale = scale.get();
        let previous = previous.filter(|p| p.0 == scale).map(|p| p.1);
        (scale, held(previous, visible(), 1., 0.25, device.get()))
    });
    let mounted = Memo::new(move |previous: Option<&(f32, Area)>| {
        let scale = scale.get();
        let previous = previous.filter(|p| p.0 == scale).map(|p| p.1);
        (scale, held(previous, visible(), 0.5, 0.1, device.get()))
    });

    let (layers, layer_views) = Layers::new();
    let paint = RenderEffect::new(move |_| {
        let Some(laid) = current.get() else {
            layers.show(Scene::default());
            return;
        };
        let area = painted.get().1;
        let scene = selection.with(|selection| {
            scene::build(&Input {
                graph: &laid.graph,
                program: &laid.program,
                selection,
                cursor: cursor.get(),
                scale: scale.get(),
                device: device.get(),
                area,
                detailed: detailed.get(),
            })
        });
        layers.show(scene);
    });
    on_cleanup_local(move || {
        drop((layout, measure, aim, saved, paint));
    });

    let selected_block = Memo::new(move |_| {
        let cursor = cursor.get();
        current.with(|l| l.as_ref()?.graph.node_at(cursor).map(|n| n.start))
    });
    let cx = Ctx {
        scale,
        device,
        area: mounted,
        selection,
        cursor,
        selected_block,
        text: state.text,
    };
    let blocks = Memo::new(move |_| {
        if !detailed.get() {
            return Vec::new();
        }
        let Some(laid) = current.get() else {
            return Vec::new();
        };
        let (scale, area) = mounted.get();
        let indices = laid.graph.visible_nodes(
            [area[0] / scale, area[1] / scale],
            [area[2] / scale, area[3] / scale],
        );
        indices
            .into_iter()
            .map(|i| (laid.clone(), i))
            .collect::<Vec<_>>()
    });
    let labels = Memo::new(move |_| {
        if scale.get() < LABEL_SCALE {
            return Vec::new();
        }
        let Some(laid) = current.get() else {
            return Vec::new();
        };
        let (scale, area) = mounted.get();
        let indices = laid.graph.visible_edges(
            [area[0] / scale, area[1] / scale],
            [area[2] / scale, area[3] / scale],
        );
        indices
            .into_iter()
            .filter(|&i| {
                let [x, y] = laid.graph.edges[i].points[0].map(|v| v * scale);
                area[0] <= x && x <= area[2] && area[1] <= y && y <= area[3]
            })
            .map(|i| (laid.clone(), i))
            .collect::<Vec<_>>()
    });
    let painted_area = move |index: usize| {
        let area = painted.get().1;
        px([area[0], area[1], area[2] - area[0], area[3] - area[1]][index])
    };

    // Pointer handling is on the surface, which hit-tests the layout instead of the rows. Pointer
    // events carry no box, so the box of the surface comes from the last completed frame of its
    // node.
    let local = move |position: zgui::geom::Point<CssPx, zgui::geom::Css>| {
        let device = surface.scale().max(0.1);
        let origin = surface
            .window_bounds()
            .map_or([0., 0.], |b| [b.origin.x.0 / device, b.origin.y.0 / device]);
        [position.x.0 - origin[0], position.y.0 - origin[1]]
    };
    let hit = move |at: [f32; 2]| -> Option<(Laid, usize, Hit)> {
        let laid = current.get_untracked()?;
        let size = state.size.get_untracked();
        let overview = state.overview.get_untracked();
        if overview.visible {
            let [x, y] = overview_position(overview.position, size);
            if (x..x + OVERVIEW_SIZE[0]).contains(&at[0])
                && (y..y + OVERVIEW_SIZE[1]).contains(&at[1])
            {
                return None;
            }
        }
        let point = state.camera.get_untracked().unproject(at, size);
        let (node, hit) = laid.graph.hit(point)?;
        Some((laid, node, hit))
    };
    let pan = StoredValue::new_local(None::<[f32; 2]>);
    let rows = StoredValue::new_local(None::<RowDrag>);
    let menu = RwSignal::new_local(None::<u64>);
    let press = {
        let requests = requests.clone();
        move |ev: &mut EventCx<'_, events::PointerDown>| {
            let at = local(ev.position);
            // A press stops the camera where it is (during a coast, for example).
            state.settle();
            match ev.button {
                Some(PointerButton::Primary) => {
                    requests(Request::Focus);
                    let Some((laid, node, hit)) = hit(at) else {
                        return;
                    };
                    if hit == Hit::Header {
                        requests(Request::SelectBlock(laid.graph.nodes[node].start));
                        return;
                    }
                    let Some(address) =
                        row_address(&laid, node, hit).filter(|_| hit != Hit::Comment)
                    else {
                        return;
                    };
                    let shift = ev.modifiers.held().shift();
                    let anchor = if shift {
                        cursor.get_untracked()
                    } else {
                        address
                    };
                    rows.set_value(Some(RowDrag {
                        y: at[1],
                        anchor,
                        head: address,
                    }));
                    requests(if shift {
                        Request::Extend(address)
                    } else {
                        Request::Select(address)
                    });
                }
                Some(PointerButton::Middle) => {
                    requests(Request::Focus);
                    pan.set_value(Some([ev.position.x.0, ev.position.y.0]));
                    ev.capture_pointer();
                    ev.prevent_default();
                }
                Some(PointerButton::Secondary) => {
                    // Headings, edges, and empty space have no menu.
                    match hit(at).and_then(|(laid, node, hit)| row_address(&laid, node, hit)) {
                        Some(address) => menu.set(Some(address)),
                        None => {
                            ev.stop_propagation();
                            ev.prevent_default();
                        }
                    }
                }
                _ => {}
            }
        }
    };
    let ask = move |ev: &mut EventCx<'_, events::ContextMenu>| {
        let at = local(ev.position);
        match hit(at).and_then(|(laid, node, hit)| row_address(&laid, node, hit)) {
            Some(address) => menu.set(Some(address)),
            None => {
                ev.stop_propagation();
                ev.prevent_default();
            }
        }
    };
    let drag = {
        let requests = requests.clone();
        move |ev: &mut EventCx<'_, events::PointerMove>| {
            if let Some(last) = pan.get_value() {
                let now = [ev.position.x.0, ev.position.y.0];
                pan.set_value(Some(now));
                state.settle();
                state
                    .camera
                    .update(|c| *c = c.panned([last[0] - now[0], last[1] - now[1]]));
                return;
            }
            // Dragging selects rows only within the block where the drag started. Crossing into
            // another block would also select every block laid out between them.
            let Some(mut drag) = rows.get_value() else {
                return;
            };
            let at = local(ev.position);
            if (at[1] - drag.y).abs() <= 3. {
                return;
            }
            let Some((laid, node, hit @ Hit::Line(_))) = hit(at) else {
                return;
            };
            let Some(address) = row_address(&laid, node, hit) else {
                return;
            };
            let block = &laid.graph.nodes[node];
            if (block.start..block.end).contains(&drag.anchor) && drag.head != address {
                drag.head = address;
                rows.set_value(Some(drag));
                requests(Request::Extend(address));
            }
        }
    };
    let release = move |ev: &mut EventCx<'_, events::PointerUp>| {
        if pan.get_value().is_some() {
            pan.set_value(None);
            ev.release_pointer();
        }
        rows.set_value(None);
        state.text.end_drag();
    };
    // Pointer moves carry no button state, so a release elsewhere (on the toolbar, in another
    // panel, or outside the window) must also end drags.
    let abandon = move || {
        rows.set_value(None);
        state.text.end_drag();
    };
    let wheel = move |ev: &mut EventCx<'_, events::Wheel>| {
        let delta = ev.delta.to_pixels(CssPx(24.));
        let (dx, dy) = (delta.width.0, delta.height.0);
        // The steps of a wheel ease, and the movement of a touchpad follows the fingers.
        let stepped = crate::panels::program::graph::motion::stepped(&ev.delta, (**ev).phase);
        if ev.modifiers.held().primary() {
            let at = local(ev.position);
            let factor = crate::widgets::wheel::zoom(&ev.delta);
            if stepped {
                state.zoom_smoothly(factor, Some(at));
            } else {
                state.zoom_now(factor, at);
            }
        } else if stepped {
            state.pan_smoothly([dx, dy]);
        } else {
            state.settle();
            state.camera.update(|c| *c = c.panned([dx, dy]));
            if let Some(coast) = state.inertia.follow((**ev).phase, [dx, dy], ev.timestamp) {
                state.coast(coast);
            }
        }
        ev.prevent_default();
        ev.stop_propagation();
    };
    let keys = move |held: Modifiers| state.text.set_command(held.held().primary());

    let toolbar_requests = requests.clone();
    let block_requests = requests.clone();
    let label_requests = requests.clone();
    let overview_shown = Memo::new(move |_| state.overview.with(|o| o.visible));
    let overview_selected = Signal::derive_local(move || {
        let cursor = cursor.get();
        current.with(|laid| {
            let graph = &laid.as_ref()?.graph;
            graph
                .node_at(cursor)
                .map(|n| Rect::node(n, overview_scale(graph)))
        })
    });
    let overview_visible = Signal::derive_local(move || {
        let (camera, size) = (state.camera.get(), state.size.get());
        let scale = camera.zoom();
        let (width, height) = (size[0] / scale, size[1] / scale);
        [
            camera.center[0] - width / 2.,
            camera.center[1] - height / 2.,
            width,
            height,
        ]
    });
    view! {
        column(
            class = "kirin-graph",
            on:key_down = move |ev| keys(ev.modifiers),
            on:key_up = move |ev| keys(ev.modifiers),
            on:pointer_up = move |_| abandon()
        ) {
            if move || current.with(Option::is_some) {
                Toolbar(state = state, requests = toolbar_requests.clone())
            }
            ContextMenu {
                ContextMenuTrigger(class = "kirin-graph-trigger") {
                    box(
                        class = "kirin-graph-surface",
                        node_ref = surface,
                        on:pointer_down = press,
                        on:pointer_move = drag,
                        on:pointer_up = release,
                        on:wheel = wheel,
                        on:context_menu = ask,
                        on:pointer_leave = move |_| abandon(),
                        on:pointer_cancel = move |_| abandon()
                    ) {
                        box(
                            class = "kirin-graph-world",
                            style:transform = move || {
                                let c = corner.get();
                                Some(format!("translate({}px, {}px) scale({})", -c[0], -c[1], ratio.get()))
                            },
                            style:font-size = move || px(14. * scale.get())
                        ) {
                            box(
                                class = "kirin-graph-layers",
                                style:left = move || painted_area(0),
                                style:top = move || painted_area(1),
                                style:width = move || painted_area(2),
                                style:height = move || painted_area(3)
                            ) {
                                {layer_views}
                            }
                            for item in move || blocks.get(), key = |(laid, i): &(Laid, usize)| (Arc::as_ptr(&laid.graph) as usize, *i) {
                                Block(laid = item.0.clone(), index = item.1, cx = cx, requests = block_requests.clone())
                            }
                            for item in move || labels.get(), key = |(laid, i): &(Laid, usize)| (Arc::as_ptr(&laid.graph) as usize, *i) {
                                EdgeLabel(edge = item.0.graph.edges[item.1].clone(), cx = cx, requests = label_requests.clone())
                            }
                        }
                        {move || {
                            let laid = current.get()?;
                            overview_shown.get().then(|| AnyView::new(view! {
                                Overview(
                                    state = state,
                                    graph = laid.graph.clone(),
                                    selected = overview_selected,
                                    visible = overview_visible
                                )
                            }))
                        }}
                        {move || match (key.with(Option::is_some), current.with(Option::is_some)) {
                            (false, _) => Some(AnyView::new(view! {
                                box(class = "kirin-graph-message") {
                                    EmptyState(
                                        icon = icons::NETWORK,
                                        title = "No control-flow graph here".to_owned(),
                                        detail = "Select an address inside a function to see its graph.".to_owned()
                                    )
                                }
                            })),
                            (true, false) => Some(AnyView::new(view! {
                                box(class = "kirin-graph-message") {
                                    Loading(title = "Laying out control flow…".to_owned())
                                }
                            })),
                            (true, true) => None,
                        }}
                    }
                }
                ContextMenuContent {
                    {menu_items(menu, row_menu.clone())}
                }
            }
        }
    }
}
