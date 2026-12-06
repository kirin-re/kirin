//! The minimap, an overview of functions, code and data that replaces the vertical scrollbar.
//!
//! Memory with no bytes stays blank, and larger regions are labelled. The thumb marks the rows on
//! screen and a line marks the selection. Clicking or dragging scrolls the listing.

use std::sync::Arc;

use crate::state::reactive::Shared;
use kirin_app::program_view::minimap::{Bin, Overview, scroll_row, thumb};
use zgui::canvas::{Brush, ShapeBuilder};
use zgui::elements::kurbo::{BezPath, Rect, Shape as _};
use zgui::prelude::*;
use zgui_ui::prelude::*;

use super::viewport::{Position, Reveal, Viewport};
use crate::panels::program::model::ProgramModel;

/// Width of the minimap in CSS pixels.
pub const WIDTH: f32 = 64.0;

/// Tests whether a bin holds the kind of mark that one canvas draws.
type Mark = fn(&Bin) -> bool;

fn layer(
    overview: Memo<Shared<Overview>>,
    mark: Mark,
    x: f64,
    width: f64,
    class: &'static str,
) -> impl IntoView {
    zgui::elements::canvas()
        .class("kl-minimap-layer")
        .class(class)
        .draw(move |cx| {
            let overview = overview.get();
            let height = f64::from(cx.size.height.0);
            if height <= 0.0 || overview.bins.is_empty() {
                return;
            }
            // Merge bins finer than two pixels before painting: no alpha stacking or striping.
            let count = overview
                .bins
                .len()
                .min((height / 2.0).ceil().max(1.0) as usize);
            let bin_height = height / count as f64;
            let mut path = BezPath::new();
            for index in 0..count {
                let sources = &overview.bins[index * overview.bins.len() / count
                    ..(index + 1) * overview.bins.len() / count];
                if sources.iter().any(mark) {
                    let y = index as f64 * bin_height;
                    path.extend(
                        Rect::new(x, y, x + width, y + bin_height.max(1.0)).path_elements(0.1),
                    );
                }
            }
            if !path.elements().is_empty() {
                cx.scene.push(
                    ShapeBuilder::new(path)
                        .fill(Brush::Inherited { alpha: 1.0 })
                        .build(),
                );
            }
        })
}

/// Returns a region label shortened to fit, as `abc…wxyz`.
fn short(name: &str) -> String {
    let count = name.chars().count();
    if count > 8 {
        format!(
            "{}…{}",
            name.chars().take(3).collect::<String>(),
            name.chars().skip(count - 4).collect::<String>()
        )
    } else {
        name.to_owned()
    }
}

// `view!`'s `if` and `for` take a closure expression, even around a named closure.
#[allow(clippy::redundant_closure)]
#[component]
pub fn Minimap(model: ProgramModel, viewport: Memo<Viewport>) -> impl IntoView {
    let node = NodeRef::new();
    let size = node.observe_border_size();
    let overview = Memo::new(move |_| model.view.with(|v| Shared::new(Arc::clone(&v.overview))));
    let height = move || {
        let scale = node.scale().max(0.1);
        size.get().map_or(0.0, |s| s.height.0 / scale)
    };
    let geometry = move || {
        let viewport = viewport.get();
        let top = viewport.top.row() as f32;
        thumb(
            height(),
            overview.with(|o| o.rows),
            viewport.fit() as f32,
            top,
        )
    };
    let selected = Memo::new(move |_| {
        let address = model.selection.with(|s| s.location().virtual_address);
        model.listing.with(|l| l.row_for_address(address))
    });
    let marker = move || {
        let row = selected.get()?;
        let rows = overview.with(|o| o.rows).max(1);
        let height = height();
        Some(format!(
            "{}px",
            (height * row as f32 / rows as f32).min(height - 2.0)
        ))
    };
    let labels = move || {
        let height = height();
        overview.with(|o| {
            o.labels(height, height)
                .into_iter()
                .map(|(y, name)| (y.to_bits(), short(name)))
                .collect::<Vec<_>>()
        })
    };
    let grab = StoredValue::new_local(None::<f32>);
    let scroll = move |y: f32| {
        let Some(bounds) = node.window_bounds() else {
            return;
        };
        let scale = node.scale().max(0.1);
        let track = bounds.size.height.0 / scale;
        let viewport = viewport.get_untracked();
        let visible = viewport.fit() as f32;
        let rows = model.view.with_untracked(|v| v.listing.len());
        let (_, size) = thumb(track, rows, visible, 0.0);
        let row = scroll_row(
            y - bounds.origin.y.0 / scale,
            grab.get_value().unwrap_or(size / 2.0),
            track,
            size,
            rows,
            visible,
        );
        model.scroll_to(viewport.clamp(Position::at(row)));
    };
    let scroll_to_selection = move || {
        let row = model
            .view
            .with_untracked(|v| v.listing.row_for_address(v.selected_address()));
        if let Some(row) = row {
            model.scroll_to(model.viewport_now().reveal(row, Reveal::Nearest));
        }
    };
    let app = model.app;
    view! {
        ContextMenu {
            ContextMenuTrigger(class = "kl-minimap-area") {
                Tooltip(delay = std::time::Duration::from_millis(600)) {
                    TooltipTrigger(class = "kl-minimap-trigger") {
                        box(
                            node_ref = node,
                            class = "kl-minimap",
                            on:pointer_down = move |ev| {
                                if ev.button != Some(PointerButton::Primary) {
                                    return;
                                }
                                ev.stop_propagation();
                                ev.capture_pointer();
                                let (top, size) = geometry();
                                let y = node
                                    .window_bounds()
                                    .map_or(0.0, |b| ev.position.y.0 - b.origin.y.0 / node.scale().max(0.1));
                                grab.set_value(Some(if y >= top && y <= top + size { y - top } else { size / 2.0 }));
                                scroll(ev.position.y.0);
                            },
                            on:pointer_move = move |ev| {
                                if grab.get_value().is_some() {
                                    scroll(ev.position.y.0);
                                }
                            },
                            on:pointer_up = move |ev| {
                                grab.set_value(None);
                                ev.release_pointer();
                            },
                            on:wheel = move |ev| {
                                ev.stop_propagation();
                                ev.prevent_default();
                                let viewport = viewport.get_untracked();
                                let line = viewport.row_height * crate::widgets::wheel::ROWS_PER_LINE;
                                let dy = ev.delta.to_pixels(zgui::geom::CssPx(line)).height.0;
                                model.scroll_to(viewport.scrolled(dy));
                            }
                        ) {
                            {layer(overview, |b| b.functions, 4.0, 4.0, "kl-minimap-functions")}
                            {layer(overview, |b| b.code, 10.0, 38.0, "kl-minimap-code")}
                            {layer(overview, |b| b.data, 24.0, 32.0, "kl-minimap-data")}
                            for label in move || labels(), key = |label: &(u32, String)| label.clone() {
                                text(class = "kl-minimap-label", style:top = format!("{}px", f32::from_bits(label.0))) {{label.1.clone()}}
                            }
                            box(
                                class = "kl-minimap-thumb",
                                style:top = move || Some(format!("{}px", geometry().0)),
                                style:height = move || Some(format!("{}px", geometry().1))
                            ) {
                                box(class = "kl-minimap-grip")
                            }
                            box(
                                class = "kl-minimap-selection",
                                class:kl-hidden = move || selected.get().is_none(),
                                style:top = marker
                            )
                        }
                    }
                    TooltipContent {"Overview of functions, code and data. Click or drag to scroll"}
                }
            }
            ContextMenuContent {
                MenuItem(on_select = UnsyncCallback::new(move |()| scroll_to_selection())) {"Scroll to selection"}
                MenuSeparator()
                MenuItem(on_select = UnsyncCallback::new(move |()| app.prefs.edit(|p| p.linear_minimap = false))) {"Hide minimap"}
            }
        }
    }
}
