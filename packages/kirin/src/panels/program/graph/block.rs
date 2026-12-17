//! Detailed graph blocks.
//!
//! At zooms of [`DETAIL_SCALE`](crate::widgets::graph::DETAIL_SCALE) and above, the
//! graph draws each block as elements for its heading, function comment, and rows in view.

use std::rc::Rc;

use kirin_app::assembly;
use kirin_app::program_view::graph::{BLOCK_HEADER_HEIGHT, INSTRUCTION_HEIGHT};
use zgui::prelude::*;

use crate::panels::program::graph::assembly_style::AssemblyTextProps;
use crate::panels::program::graph::context::{Ctx, Request, Requests, px, rows_in, slot};
use crate::panels::program::graph::scene::selected;
use crate::panels::program::graph::state::Laid;
use crate::panels::program::graph::text_selection::{Links, SelectableTextProps};
use crate::widgets::graph::camera::snap_to_device;

/// Shows block `index` of `laid` at its place in world pixels.
#[component]
pub(crate) fn Block(laid: Laid, index: usize, cx: Ctx, requests: Requests) -> impl IntoView {
    let node = &laid.graph.nodes[index];
    let (origin, size, start) = (node.origin, node.size, node.start);
    let title = node.title.clone();
    let comment = node.function_comment.clone();
    let place = Memo::new(move |_| {
        let (scale, device) = (cx.scale.get(), cx.device.get());
        let snap = |v: f32| snap_to_device(v * scale, device);
        let (left, top) = (snap(origin[0]), snap(origin[1]));
        [
            left,
            top,
            snap(origin[0] + size[0]) - left,
            snap(origin[1] + size[1]) - top,
        ]
    });
    let slot_of = move |y0: f32, y1: f32| {
        let (scale, device) = (cx.scale.get(), cx.device.get());
        slot(origin[1], y0, y1, scale, device)
    };
    let rows = {
        let graph = laid.graph.clone();
        Memo::new(move |_| {
            let scale = cx.scale.get();
            let area = cx.area.get().1;
            rows_in(&graph.nodes[index], area, scale).collect::<Vec<_>>()
        })
    };
    let comment_row = comment.map(|comment| {
        let at = move || {
            slot_of(
                BLOCK_HEADER_HEIGHT,
                BLOCK_HEADER_HEIGHT + INSTRUCTION_HEIGHT,
            )
        };
        view! {
            box(
                class = "kirin-graph-row kirin-graph-comment",
                style:top = move || px(at().0),
                style:height = move || px(at().1)
            ) {{comment}}
        }
    });
    let header = move || slot_of(0., BLOCK_HEADER_HEIGHT);
    view! {
        box(
            class = "kirin-graph-block",
            class:kirin-graph-selected-block = move || cx.selected_block.get() == Some(start),
            style:left = move || px(place.get()[0]),
            style:top = move || px(place.get()[1]),
            style:width = move || px(place.get()[2]),
            style:height = move || px(place.get()[3])
        ) {
            box(class = "kirin-graph-block__header kirin-ellipsis", style:height = move || px(header().1)) {
                text {{title}}
            }
            {comment_row}
            for line in move || rows.get(), key = |line: &usize| *line {
                Row(laid = laid.clone(), node = index, line = line, cx = cx, requests = requests.clone())
            }
            box(class = "kirin-graph-block__border")
        }
    }
}

/// Shows instruction row `line` of block `node`.
///
/// If the instruction has a label, it is shown in a row above the instruction.
#[component]
fn Row(laid: Laid, node: usize, line: usize, cx: Ctx, requests: Requests) -> impl IntoView {
    let block = &laid.graph.nodes[node];
    let entry = &block.lines[line];
    let instruction = &laid.program.instructions[entry.index];
    let (address, len) = (instruction.address, instruction.bytes.len());
    let (top, offset) = (block.origin[1], entry.offset);
    let at = move |y0: f32, y1: f32| slot(top, y0, y1, cx.scale.get(), cx.device.get());
    let digits = laid.graph.address_digits;
    let label = entry.label.as_ref().map(|label| {
        let line = assembly::label(label);
        view! {
            box(
                class = "kirin-graph-row",
                style:top = move || px(at(offset - INSTRUCTION_HEIGHT, offset).0),
                style:height = move || px(at(offset - INSTRUCTION_HEIGHT, offset).1)
            ) {
                AssemblyText(line = line)
            }
        }
    });
    let links = (!entry.links.is_empty()).then(|| {
        let (follow, hover) = (requests.clone(), requests.clone());
        Links {
            ranges: entry.links.clone(),
            follow: Rc::new(move |target| {
                follow(Request::Focus);
                follow(Request::Navigate(target));
            }),
            hover: Some(Rc::new(move |target, bounds| {
                hover(Request::Hover { target, bounds })
            })),
        }
    });
    let follow = requests.clone();
    let order = ((entry.index as u64) << 16) | (line as u64 & 0xffff);
    let show_address = entry.show_address;
    let assembly = entry.assembly.clone();
    view! {
        {label}
        box(
            class = "kirin-graph-row",
            class:kirin-graph-selected-row = move || {
                let cursor = cx.cursor.get();
                cx.selection.with(|s| selected(s, cursor, address, len))
            },
            style:top = move || px(at(offset, offset + INSTRUCTION_HEIGHT).0),
            style:height = move || px(at(offset, offset + INSTRUCTION_HEIGHT).1)
        ) {
            text(
                class = "kirin-graph-address",
                style:visibility = (!show_address).then(|| "hidden".to_owned()),
                on:double_click = move |ev| {
                    if show_address {
                        ev.stop_propagation();
                        follow(Request::Follow(address));
                    }
                }
            ) {{format!("{address:0digits$x}")}}
            SelectableText(
                selection = cx.text,
                order = order,
                line = assembly,
                links = links,
                filler = instruction.filler
            )
        }
    }
}
