//! Floating overview map of the whole graph.
//!
//! The overview is a small map of the whole graph that floats over it. It shows the selected block
//! and visible area.
//!
//! Pressing or dragging on the map moves the camera to that point. Dragging the header moves the
//! overview. The × button hides it.

use std::sync::Arc;

use crate::widgets::{IconProps, icons};
use kirin_app::program_view::graph::{Graph, overview::Rect};
use zgui::canvas::zgui_color::Color;
use zgui::geom::{CssPx, Device, DevicePx, Point, Size};
use zgui::prelude::*;
use zgui_ui::prelude::*;

use crate::panels::program::graph::camera::{
    OVERVIEW_HEADER, OVERVIEW_SIZE, overview_position, overview_scale,
};
use crate::panels::program::graph::context::px;
use crate::panels::program::graph::state::GraphState;

/// Element that paints the overview rectangles of the graph in its CSS `color`.
struct Blocks {
    rects: Vec<Rect>,
}

impl CustomElement for Blocks {
    fn layout(&mut self, cx: &mut CustomLayoutCx<'_>) -> CustomMeasured {
        CustomMeasured {
            width: cx.known_width.unwrap_or(0.),
            height: cx.known_height.unwrap_or(0.),
            ..CustomMeasured::default()
        }
    }

    fn paint(&mut self, painter: &mut ScenePainter<'_>) {
        let (device, color): (f32, Color) = (painter.scale(), painter.current_color());
        for rect in &self.rects {
            let area = zgui::geom::Rect::<DevicePx, Device>::new(
                Point::new(
                    DevicePx(rect.origin[0] * device),
                    DevicePx(rect.origin[1] * device),
                ),
                Size::new(
                    DevicePx(rect.size[0] * device),
                    DevicePx(rect.size[1] * device),
                ),
            );
            painter.fill(area, 0., color);
        }
    }

    fn custom_properties_read(&self) -> Option<&'static [&'static str]> {
        Some(&[])
    }
}

#[derive(Clone, Copy)]
enum Drag {
    /// Moves the overview. The fields are the pointer position and overview corner at the time of
    /// the press.
    Move([f32; 2], [f32; 2]),
    /// Moves the camera while the pointer drags over the map.
    Navigate,
}

#[component]
pub(crate) fn Overview(
    state: GraphState,
    graph: Arc<Graph>,
    /// Selected block as a rectangle at the scale of the map.
    selected: Signal<Option<Rect>, LocalStorage>,
    /// Visible area in layout units as `[x, y, width, height]`.
    visible: Signal<[f32; 4], LocalStorage>,
) -> impl IntoView {
    let map_scale = overview_scale(&graph);
    let (blocks, handle) = zgui::custom::custom(Blocks {
        // The rectangles are already in map pixels at the scale that `overview_scale` gives.
        rects: graph.overview.clone(),
    });
    let _keep = handle;
    let drag = StoredValue::new_local(None::<Drag>);
    let corner = move || overview_position(state.overview.with(|o| o.position), state.size.get());
    let size = graph.size;
    let navigate = move |position: zgui::geom::Point<CssPx, zgui::geom::Css>, map: [f32; 2]| {
        let local = [position.x.0 - map[0] - 8., position.y.0 - map[1] - 8.];
        state.camera.update(|camera| {
            camera.center = [
                (local[0] / map_scale).clamp(0., size[0]),
                (local[1] / map_scale).clamp(0., size[1]),
            ];
        });
    };
    // Pointer events have no geometry, so the box of the map is read from the last laid-out frame.
    let map = NodeRef::new();
    let css_origin = move || {
        let device = map.scale().max(0.1);
        map.window_bounds()
            .map_or([0., 0.], |b| [b.origin.x.0 / device, b.origin.y.0 / device])
    };
    let rect_style = move |rect: Option<[f32; 4]>, index: usize| rect.and_then(|r| px(r[index]));
    let viewport = move || {
        let v = visible.get();
        Some([
            8. + v[0] * map_scale,
            8. + v[1] * map_scale,
            v[2] * map_scale,
            v[3] * map_scale,
        ])
    };
    let chosen = move || {
        selected
            .get()
            .map(|r| [8. + r.origin[0], 8. + r.origin[1], r.size[0], r.size[1]])
    };
    view! {
        box(
            class = "kirin-graph-overview",
            style:left = move || px(corner()[0]),
            style:top = move || px(corner()[1]),
            style:width = px(OVERVIEW_SIZE[0]),
            style:height = px(OVERVIEW_SIZE[1]),
            on:pointer_down = move |ev| ev.stop_propagation(),
            on:context_menu = move |ev| ev.stop_propagation(),
            on:wheel = move |ev| ev.stop_propagation()
        ) {
            row(
                class = "kirin-graph-overview__header",
                style:height = px(OVERVIEW_HEADER),
                on:pointer_down = move |ev| {
                    if ev.button != Some(PointerButton::Primary) {
                        return;
                    }
                    let at = corner();
                    drag.set_value(Some(Drag::Move([ev.position.x.0, ev.position.y.0], at)));
                    ev.capture_pointer();
                },
                on:pointer_move = move |ev| {
                    if let Some(Drag::Move(start, origin)) = drag.get_value() {
                        let position = [
                            origin[0] + ev.position.x.0 - start[0],
                            origin[1] + ev.position.y.0 - start[1],
                        ];
                        state.overview.update(|o| o.position = Some(position));
                    }
                },
                on:pointer_up = move |ev| {
                    drag.set_value(None);
                    ev.release_pointer();
                }
            ) {
                text {"Overview"}
                Tooltip {
                    TooltipTrigger {
                        Button(
                            variant = ButtonVariant::Ghost,
                            size = ButtonSize::IconXs,
                            a11y:label = "Hide overview",
                            on:pointer_down = move |ev| ev.stop_propagation(),
                            on:click = move |_| state.overview.update(|o| o.visible = false)
                        ) {
                            Icon(icon = icons::X)
                        }
                    }
                    TooltipContent {"Hide overview"}
                }
            }
            box(
                node_ref = map,
                class = "kirin-graph-overview__map",
                on:pointer_down = move |ev| {
                    if ev.button != Some(PointerButton::Primary) {
                        return;
                    }
                    drag.set_value(Some(Drag::Navigate));
                    navigate(ev.position, css_origin());
                    ev.capture_pointer();
                },
                on:pointer_move = move |ev| {
                    if let Some(Drag::Navigate) = drag.get_value() {
                        navigate(ev.position, css_origin());
                    }
                },
                on:pointer_up = move |ev| {
                    drag.set_value(None);
                    ev.release_pointer();
                }
            ) {
                {blocks.class("kirin-graph-overview__blocks").into_view()}
                box(
                    class = "kirin-graph-overview__selected",
                    style:left = move || rect_style(chosen(), 0),
                    style:top = move || rect_style(chosen(), 1),
                    style:width = move || rect_style(chosen(), 2),
                    style:height = move || rect_style(chosen(), 3),
                    style:display = move || chosen().is_none().then(|| "none".to_owned())
                )
                box(
                    class = "kirin-graph-overview__viewport",
                    style:left = move || rect_style(viewport(), 0),
                    style:top = move || rect_style(viewport(), 1),
                    style:width = move || rect_style(viewport(), 2),
                    style:height = move || rect_style(viewport(), 3)
                )
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_map_is_drawn_at_the_overview_scale() {
        let program = kirin_core::program::sample();
        let graph = Graph::layout(&program, &program.functions[0]);
        let scale = overview_scale(&graph);
        for (rect, node) in graph.overview.iter().zip(&graph.nodes) {
            assert!((rect.origin[0] - node.origin[0] * scale).abs() < 1e-3);
        }
        assert!(graph.size[0] * scale <= OVERVIEW_SIZE[0] - 16. + 1e-3);
        assert!(graph.size[1] * scale <= OVERVIEW_SIZE[1] - OVERVIEW_HEADER - 16. + 1e-3);
    }
}
