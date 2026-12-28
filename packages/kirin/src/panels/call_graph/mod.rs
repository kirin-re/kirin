//! Call graph panel for the followed program view's current function.
//!
//! Displays a local call graph of the focused function, its direct callers, and its direct callees
//! using the shared graph viewport, overview, and painting primitives.

use std::rc::Rc;
use std::sync::{Arc, Weak};

use kirin_app::call_graph::{CallGraph, CallNode, NodeRole};
use kirin_app::commands;
use kirin_app::context::ProgramContext;
use kirin_app::program_view::graph::overview::Rect;
use kirin_core::program::Program;
use zgui::geom::CssPx;
use zgui::prelude::*;
use zgui::reactive::{RenderEffect, UnsyncCallback};

use crate::panels::bound::{self, Bound, BoundToggleProps, Kind, actions};
use crate::state::App;
use crate::state::panels::{PanelKind, Placement};
use crate::widgets::graph::camera::{
    Area, Camera, DETAIL_SCALE, OVERVIEW_SIZE, overview_position, overview_scale, snap_to_device,
};
use crate::widgets::graph::{
    GraphToolbarProps, GraphViewport, Marks, OverviewProps, PaintLayers, edge_marks, px,
};
use crate::widgets::icons;
use crate::widgets::panel_state::{EmptyStateProps, LoadingProps};

/// Kind of the Call graph panel.
pub const KIND: PanelKind = "call-graph";

/// Returns the description of the Call graph panel kind.
pub fn kind() -> Kind<CallGraphModel> {
    Kind {
        id: KIND,
        title: Rc::new(|| tr!("panel-call-graph")),
        placement: Placement::Detached(640.0, 480.0),
        create: Rc::new(|_, _| CallGraphModel::new()),
        view: Rc::new(|model, bound| {
            AnyView::new(view! { CallGraphView(model = model, bound = bound) })
        }),
        state: None,
    }
}

/// Registers the Call graph panel kind and the command that opens one.
pub fn register() {
    bound::register(kind());
    App::get()
        .commands
        .register(&commands::CALL_GRAPH, |invocation| {
            bound::add(&kind(), invocation.window);
        });
}

#[derive(Clone, Debug)]
struct CallGraphKey {
    start: u64,
    program: Weak<Program>,
}

impl CallGraphKey {
    fn new(start: u64, program: &Arc<Program>) -> Self {
        Self {
            start,
            program: Arc::downgrade(program),
        }
    }
}

impl PartialEq for CallGraphKey {
    fn eq(&self, other: &Self) -> bool {
        self.start == other.start && self.program.ptr_eq(&other.program)
    }
}

#[derive(Clone)]
struct LaidCallGraph {
    key: CallGraphKey,
    graph: Arc<CallGraph>,
}

impl PartialEq for LaidCallGraph {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key && Arc::ptr_eq(&self.graph, &other.graph)
    }
}

/// State of a Call graph panel that persists across mounts.
#[derive(Clone, Copy)]
pub struct CallGraphModel {
    viewport: GraphViewport,
    context: RwSignal<Option<ProgramContext>, LocalStorage>,
    wanted: RwSignal<Option<CallGraphKey>, LocalStorage>,
    laid: RwSignal<Option<LaidCallGraph>, LocalStorage>,
    busy: RwSignal<bool, LocalStorage>,
    selected: RwSignal<Option<u64>, LocalStorage>,
    fit_pending: RwSignal<bool, LocalStorage>,
    center_pending: RwSignal<bool, LocalStorage>,
}

impl CallGraphModel {
    fn new() -> Self {
        Self {
            viewport: GraphViewport::new(),
            context: RwSignal::new_local(None),
            wanted: RwSignal::new_local(None),
            laid: RwSignal::new_local(None),
            busy: RwSignal::new_local(false),
            selected: RwSignal::new_local(None),
            fit_pending: RwSignal::new_local(false),
            center_pending: RwSignal::new_local(false),
        }
    }

    fn refresh(self, context: Option<ProgramContext>) {
        self.context.set(context.clone());
        let key = context.and_then(|c| {
            let func = c.program.function_at(c.address())?;
            Some(CallGraphKey::new(func.start, &c.program))
        });
        if self.wanted.get_untracked() != key {
            self.wanted.set(key);
        }
    }
}

fn build_scene(
    graph: &CallGraph,
    selected: Option<u64>,
    scale: f32,
    device: f32,
    area: Area,
) -> Vec<Marks> {
    // Layer order: edge (0), edge-active (1), block (2), border (3), border-selected (4).
    let mut layers: Vec<Marks> = (0..5).map(|_| Marks::default()).collect();
    let x = |v: f32| ((v - area[0]) * device).round();
    let y = |v: f32| ((v - area[1]) * device).round();
    let low = [area[0] / scale, area[1] / scale];
    let high = [area[2] / scale, area[3] / scale];
    let selected_index = selected.and_then(|addr| graph.node_at(addr).map(|(i, _)| i));
    let arrow = (5. * scale).clamp(1.5, 5.) * device;

    for index in graph.visible_edges(low, high) {
        let edge = &graph.edges[index];
        let active = selected_index == Some(edge.source) || selected_index == Some(edge.target);
        let width = if active { 2. } else { 1. } * device;
        let points: Vec<[f32; 2]> = edge
            .points
            .iter()
            .map(|p| [x(p[0] * scale), y(p[1] * scale)])
            .collect();
        let layer = usize::from(active);
        edge_marks(&mut layers[layer], &points, width, arrow);
    }

    if scale >= DETAIL_SCALE {
        return layers;
    }

    let radius = 2. * device;
    let line = device.round().max(1.);
    for index in graph.visible_nodes(low, high) {
        let node = &graph.nodes[index];
        let left = x(node.origin[0] * scale);
        let top = y(node.origin[1] * scale);
        let right = x((node.origin[0] + node.size[0]) * scale);
        let bottom = y((node.origin[1] + node.size[1]) * scale);
        let frame = [left, top, right - left, bottom - top];
        layers[2].fills.push((frame, radius));
        let border_layer = if selected_index == Some(index) { 4 } else { 3 };
        layers[border_layer].outlines.push((frame, radius, line));
    }

    layers
}

fn role_label(role: NodeRole) -> Option<String> {
    match role {
        NodeRole::Root => None,
        NodeRole::Caller => Some(tr!("call-graph-role-caller")),
        NodeRole::Callee => Some(tr!("call-graph-role-callee")),
        NodeRole::Both => Some(tr!("call-graph-role-both")),
    }
}

#[component]
fn CallGraphView(model: CallGraphModel, bound: Bound) -> impl IntoView {
    crate::widgets::graph::install_stylesheet();
    install_stylesheet("kirin-call-graph", include_str!("call_graph.css"));

    model.viewport.timers.set_value(Timers::current());
    on_cleanup_local(move || {
        model.viewport.settle();
        model.viewport.end_zoom();
        let _ = model.viewport.timers.try_set_value(None);
    });

    let sync = RenderEffect::new(move |_| {
        model.refresh(bound.retained.get());
    });

    let layout = RenderEffect::new(move |_| {
        let Some(wanted) = model.wanted.get() else {
            return;
        };
        if model.busy.get()
            || model
                .laid
                .with(|l| l.as_ref().is_some_and(|l| l.key == wanted))
        {
            return;
        }
        let Some(context) = model.context.get_untracked() else {
            return;
        };
        let program = context.program.clone();
        let references = context.references.clone();
        let start = wanted.start;
        model.busy.set(true);
        zgui::reactive::spawn_detached(async move {
            let graph =
                blocking(move || CallGraph::layout(&program, &references, start).map(Arc::new))
                    .await;
            let _ = model.busy.try_set(false);
            if model
                .wanted
                .try_get_untracked()
                .as_ref()
                .and_then(|w| w.as_ref())
                != Some(&wanted)
            {
                return;
            }
            let Some(graph) = graph else {
                return;
            };
            let laid = LaidCallGraph { key: wanted, graph };
            let _ = model.laid.try_update(|l| *l = Some(laid));
        });
    });

    let current = Memo::new(move |_| {
        let start = model.wanted.get()?.start;
        model
            .laid
            .with(|l| l.clone().filter(|l| l.key.start == start))
    });

    let device: Signal<f32, LocalStorage> = match try_use_window() {
        Some(window) => {
            let scale = window.scale();
            Signal::derive_local(move || scale.get().max(0.1))
        }
        None => Signal::stored_local(1.),
    };

    let surface = NodeRef::new();
    let content = surface.observe_content_size();
    let measure = RenderEffect::new(move |_| {
        let (size, device) = (content.get(), device.get());
        let size = [size.width.0 / device, size.height.0 / device];
        if model.viewport.size.get_untracked() != size {
            model.viewport.size.set(size);
        }
    });

    let aim = RenderEffect::new(move |_| {
        let Some(laid) = current.get() else {
            return;
        };
        let size = model.viewport.size.get();
        if size[0] <= 0. || size[1] <= 0. {
            return;
        }
        let fit_pending = model.fit_pending.get();
        let center_pending = model.center_pending.get();
        let mut camera = model.viewport.camera.get_untracked();
        let function_changed = camera.function != Some(laid.key.start);

        if function_changed {
            model.selected.set(Some(laid.key.start));
        }
        if fit_pending || function_changed {
            model.fit_pending.set(false);
            model.center_pending.set(false);
            model
                .viewport
                .fit_now(laid.graph.size, Some(laid.key.start));
            return;
        }
        if center_pending {
            model.center_pending.set(false);
            let target = model
                .selected
                .get_untracked()
                .and_then(|addr| laid.graph.node_at(addr).map(|(i, _)| i))
                .unwrap_or(laid.graph.root_index);
            camera.center = laid.graph.center_of(target);
            camera.function = Some(laid.key.start);
            model.viewport.camera.set(camera);
        }
    });

    let scale = model.viewport.laid_out_zoom;
    let ratio = Memo::new(move |_| model.viewport.camera.with(Camera::zoom) / scale.get());
    let corner = Memo::new(move |_| {
        model
            .viewport
            .camera
            .with(|c| c.corner(model.viewport.size.get(), device.get()))
    });
    let visible = move || {
        let (c, s, r) = (corner.get(), model.viewport.size.get(), ratio.get());
        [c[0] / r, c[1] / r, (c[0] + s[0]) / r, (c[1] + s[1]) / r]
    };
    let detailed = Memo::new(move |_| scale.get() >= DETAIL_SCALE);
    let painted = Memo::new(move |previous: Option<&(f32, Area)>| {
        let scale = scale.get();
        let previous = previous.filter(|p| p.0 == scale).map(|p| p.1);
        (
            scale,
            crate::widgets::graph::camera::held(previous, visible(), 1., 0.25, device.get()),
        )
    });
    let mounted = Memo::new(move |previous: Option<&(f32, Area)>| {
        let scale = scale.get();
        let previous = previous.filter(|p| p.0 == scale).map(|p| p.1);
        (
            scale,
            crate::widgets::graph::camera::held(previous, visible(), 0.5, 0.1, device.get()),
        )
    });

    let (layers, layer_views) =
        PaintLayers::new(["edge", "edge-active", "block", "border", "border-selected"]);
    let paint = RenderEffect::new(move |_| {
        let Some(laid) = current.get() else {
            layers.show((0..5).map(|_| Marks::default()).collect());
            return;
        };
        let marks = build_scene(
            &laid.graph,
            model.selected.get(),
            scale.get(),
            device.get(),
            painted.get().1,
        );
        layers.show(marks);
    });
    on_cleanup_local(move || {
        drop((sync, layout, measure, aim, paint));
    });

    let nodes = Memo::new(move |_| {
        if !detailed.get() {
            return Vec::new();
        }
        let Some(laid) = current.get() else {
            return Vec::new();
        };
        let (scale, area) = mounted.get();
        laid.graph
            .visible_nodes(
                [area[0] / scale, area[1] / scale],
                [area[2] / scale, area[3] / scale],
            )
            .into_iter()
            .map(|i| (laid.clone(), i))
            .collect::<Vec<_>>()
    });

    let painted_area = move |index: usize| {
        let area = painted.get().1;
        px([area[0], area[1], area[2] - area[0], area[3] - area[1]][index])
    };

    let local = move |position: zgui::geom::Point<CssPx, zgui::geom::Css>| {
        let device = surface.scale().max(0.1);
        let origin = surface
            .window_bounds()
            .map_or([0., 0.], |b| [b.origin.x.0 / device, b.origin.y.0 / device]);
        [position.x.0 - origin[0], position.y.0 - origin[1]]
    };

    let pan = StoredValue::new_local(None::<[f32; 2]>);
    let press = move |ev: &mut EventCx<'_, events::PointerDown>| {
        model.viewport.settle();
        if ev.button != Some(PointerButton::Primary) {
            return;
        }
        let at = local(ev.position);
        let size = model.viewport.size.get_untracked();
        let overview = model.viewport.overview.get_untracked();
        if overview.visible {
            let [x, y] = overview_position(overview.position, size);
            if (x..x + OVERVIEW_SIZE[0]).contains(&at[0])
                && (y..y + OVERVIEW_SIZE[1]).contains(&at[1])
            {
                return;
            }
        }
        pan.set_value(Some([ev.position.x.0, ev.position.y.0]));
        ev.capture_pointer();
    };
    let drag = move |ev: &mut EventCx<'_, events::PointerMove>| {
        if let Some(last) = pan.get_value() {
            let now = [ev.position.x.0, ev.position.y.0];
            pan.set_value(Some(now));
            model.viewport.settle();
            model
                .viewport
                .camera
                .update(|c| *c = c.panned([last[0] - now[0], last[1] - now[1]]));
        }
    };
    let release = move |ev: &mut EventCx<'_, events::PointerUp>| {
        if pan.get_value().is_some() {
            pan.set_value(None);
            ev.release_pointer();
        }
    };
    let wheel = move |ev: &mut EventCx<'_, events::Wheel>| {
        model.viewport.wheel(ev, local(ev.position));
    };
    let pinch = move |ev: &mut EventCx<'_, events::Pinch>| {
        model.viewport.pinch(ev, local(ev.position));
    };

    let overview_shown = Memo::new(move |_| model.viewport.overview.with(|o| o.visible));
    let overview_selected = Signal::derive_local(move || {
        let selected = model.selected.get()?;
        current.with(|laid| {
            let graph = &laid.as_ref()?.graph;
            let (_, node) = graph.node_at(selected)?;
            Some(Rect::box_at(
                node.origin,
                node.size,
                overview_scale(graph.size),
            ))
        })
    });
    let overview_visible = Signal::derive_local(move || model.viewport.visible_rect());

    view! {
        column(class = "kirin-graph") {
            row(class = "kirin-toolbar kirin-graph-toolbar kirin-call-graph-toolbar") {
                row(class = "kirin-call-graph-toolbar__controls") {
                    GraphToolbar(
                        viewport = model.viewport,
                        fit_label = tr!("call-graph-fit"),
                        center_label = tr!("call-graph-center"),
                        on_fit = UnsyncCallback::new(move |()| model.fit_pending.set(true)),
                        on_center = UnsyncCallback::new(move |()| model.center_pending.set(true))
                    )
                }
                BoundToggle(bound = bound)
            }
            box(
                class = "kirin-graph-surface",
                node_ref = surface,
                on:pointer_down = press,
                on:pointer_move = drag,
                on:pointer_up = release,
                on:wheel = wheel,
                on:pinch = pinch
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
                    for item in move || nodes.get(), key = |(laid, i): &(LaidCallGraph, usize)| (Arc::as_ptr(&laid.graph) as usize, *i) {
                        CallNodeCard(
                            model = model,
                            node = item.0.graph.nodes[item.1].clone(),
                            scale = scale,
                            device = device
                        )
                    }
                }
                {move || {
                    let laid = current.get()?;
                    overview_shown.get().then(|| AnyView::new(view! {
                        Overview(
                            viewport = model.viewport,
                            rects = laid.graph.overview.clone(),
                            graph_size = laid.graph.size,
                            selected = overview_selected,
                            visible = overview_visible
                        )
                    }))
                }}
                {move || match (model.wanted.with(Option::is_some), current.with(Option::is_some)) {
                    (false, _) => Some(AnyView::new(view! {
                        box(class = "kirin-graph-message") {
                            EmptyState(
                                icon = icons::NETWORK,
                                title = tr!("call-graph-empty"),
                                detail = tr!("call-graph-empty-detail")
                            )
                        }
                    })),
                    (true, false) => Some(AnyView::new(view! {
                        box(class = "kirin-graph-message") {
                            Loading(title = tr!("call-graph-laying-out"))
                        }
                    })),
                    (true, true) => None,
                }}
            }
        }
    }
}

#[component]
fn CallNodeCard(
    model: CallGraphModel,
    node: CallNode,
    scale: Memo<f32>,
    device: Signal<f32, LocalStorage>,
) -> impl IntoView {
    let start = node.start;
    let origin = node.origin;
    let size = node.size;
    let pos = move |axis: usize| {
        let s = scale.get();
        px(snap_to_device(origin[axis] * s, device.get()))
    };
    let dim = move |axis: usize| {
        let s = scale.get();
        let d = device.get();
        let a = snap_to_device(origin[axis] * s, d);
        let b = snap_to_device((origin[axis] + size[axis]) * s, d);
        px(b - a)
    };
    let role = role_label(node.role);

    view! {
        box(
            class = "kirin-call-node",
            class:root = node.role == NodeRole::Root,
            class:selected = move || model.selected.get() == Some(start),
            style:left = move || pos(0),
            style:top = move || pos(1),
            style:width = move || dim(0),
            style:height = move || dim(1),
            on:pointer_down = move |ev| {
                if ev.button == Some(PointerButton::Primary) {
                    ev.stop_propagation();
                    model.selected.set(Some(start));
                }
            },
            on:double_click = move |ev| {
                ev.stop_propagation();
                if let Some(context) = model.context.get_untracked() {
                    actions::go(&context, start, false);
                }
            }
        ) {
            text(class = "kirin-call-node__name") {{node.name.clone()}}
            row(class = "kirin-call-node__meta") {
                text {{node.address.clone()}}
                {role.clone().map(|r| view! { text(class = "kirin-call-node__role") {{r}} })}
            }
        }
    }
}
