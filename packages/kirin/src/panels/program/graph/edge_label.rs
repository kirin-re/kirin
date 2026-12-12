//! Labels at the start of graph edges.
//!
//! A label is drawn at the start of each edge from
//! [`LABEL_SCALE`](crate::panels::program::graph::camera::LABEL_SCALE) up.
//!
//! The taken edge of a conditional branch is labeled T, and its fall-through edge F. Other edges
//! show ↳. Clicking a label follows the edge.

use kirin_app::program_view::graph::Edge;
use zgui::prelude::*;
use zgui_ui::prelude::*;

use crate::panels::program::graph::camera::snap_to_device;
use crate::panels::program::graph::context::{Ctx, Request, Requests, px};

fn mark(label: &str) -> &'static str {
    match label {
        "true" => "T",
        "false" => "F",
        _ => "↳",
    }
}

#[component]
pub(crate) fn EdgeLabel(edge: Edge, cx: Ctx, requests: Requests) -> impl IntoView {
    let start = edge.points[0];
    let destination = edge.destination;
    let place = move |axis: usize, offset: f32| {
        px(snap_to_device(start[axis] * cx.scale.get(), cx.device.get()) + offset)
    };
    let target = format!("{destination:#x}");
    let tip = tr!(
        "graph-edge-tooltip",
        kind = edge.label.as_str(),
        destination = target.as_str(),
    );
    let name = tr!(
        "graph-follow-edge",
        kind = edge.label.as_str(),
        destination = target,
    );
    view! {
        box(
            class = "kirin-graph-edge-label",
            style:left = move || place(0, 0.),
            style:top = move || place(1, 4.)
        ) {
            Tooltip {
                TooltipTrigger {
                    Button(
                        variant = ButtonVariant::Ghost,
                        size = ButtonSize::Xs,
                        a11y:label = name,
                        on:click = move |_| requests(Request::Navigate(destination))
                    ) {{mark(&edge.label)}}
                }
                TooltipContent {{tip.clone()}}
            }
        }
    }
}
