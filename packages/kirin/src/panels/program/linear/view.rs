//! Linear listing view.
//!
//! The linear listing is rendered with the arrow gutter, the sticky heading, the minimap or
//! scrollbar, the hover card, and the context menu.
//!
//! The listing hit-tests presses against the viewport and columns, so rows need no listeners.

use crate::state::App;
use std::sync::Arc;
use std::time::Duration;

use crate::widgets::popover::{Anchor, Rect};
use kirin_app::program_view::linear::Row;
use zgui::prelude::*;
use zgui::reactive::RenderEffect;
use zgui::view::IntervalHandle;
use zgui_ui::prelude::*;

use super::arrows;
use super::columns::Part;
use super::content::{RowData, Shape};
use super::gutter::GutterProps;
use super::hover;
use super::minimap::MinimapProps;
use super::raw;
use super::row::ListingRowProps;
use super::scrollbar::{HorizontalScrollbarProps, VerticalScrollbarProps};
use super::state::Listing;
use super::sticky::StickyProps;
use super::viewport::{Position, drag_rows};
use crate::panels::program::menu::ListingMenuProps;
use crate::panels::program::model::{Geometry, ProgramModel};

/// Distance (in CSS pixels) from the listing's top or bottom edge where dragging triggers
/// autoscroll.
const EDGE: f32 = 24.0;

/// Returns the address that a press at content `x` on row `data` selects.
///
/// On a row of raw bytes, this is the byte under the pointer. On any other row, it is the address
/// of the row.
fn address_at(listing: Listing, data: &RowData, x: f32) -> u64 {
    let columns = listing.columns.get_untracked();
    if let Shape::Raw { start, end } = data.shape {
        let hit = match columns.raw_part(x) {
            Part::Hex(x) => raw::address_at(start, end, x, columns.hex_cell()),
            Part::Ascii(x) => raw::address_at(start, end, x, columns.text_cell()),
            _ => None,
        };
        if let Some(address) = hit {
            return address;
        }
    }
    data.address
}

/// Returns the part of row `data` under content `x`.
fn part(listing: Listing, data: &RowData, x: f32) -> Part {
    let columns = listing.columns.get_untracked();
    let part = if data.raw() {
        columns.raw_part(x)
    } else {
        columns.part(x)
    };
    // Only a row that folds has a chevron. On other rows, that place belongs to the gutter, or to
    // the address when the gutter is hidden.
    if part == Part::Fold && data.fold.is_none() {
        if columns.gutter {
            Part::Gutter
        } else {
            Part::Address
        }
    } else {
        part
    }
}

/// Extends the selection to the rows or bytes under the pointer during a drag.
fn drag_to(listing: Listing, x: f32, y: f32) {
    let model = listing.model;
    let Some((start_x, start_y)) = model.drag.get_value() else {
        return;
    };
    if ((x - start_x).powi(2) + (y - start_y).powi(2)).sqrt() <= 3.0 {
        return;
    }
    // Near the top and bottom edges, the autoscroll tick takes over the drag.
    if let Some((top, height)) = listing.vertical_bounds()
        && (y < top + EDGE || y > top + height - EDGE)
    {
        return;
    }
    let Some((row, x)) = listing.hit(x, y) else {
        return;
    };
    let data = listing.data(row);
    if !data.selectable || data.shape == Shape::Blank {
        return;
    }
    let address = address_at(listing, &data, x);
    if model
        .anchor
        .get_untracked()
        .is_none_or(|(_, head)| head != address)
    {
        model.extend_selection(address);
    }
}

/// Scrolls the listing one row toward the edge a drag is near or past.
///
/// Called on each tick of the drag's 50 ms timer, extending the selection to the row at the
/// scrolled edge.
fn autoscroll(listing: Listing, pointer: (f32, f32)) {
    let model = listing.model;
    let Some((top_edge, height)) = listing.vertical_bounds() else {
        return;
    };
    let Some((start_x, start_y)) = model.drag.get_value() else {
        return;
    };
    let (x, y) = pointer;
    if (y - start_y).abs() <= 3.0 && (x - start_x).abs() <= 3.0 || height <= 0.0 {
        return;
    }
    let up = if y < top_edge + EDGE {
        true
    } else if y > top_edge + height - EDGE {
        false
    } else {
        return;
    };
    let viewport = model.viewport_untracked();
    let (top, next, edge) = drag_rows(viewport.top.row(), viewport.whole_rows(), viewport.rows, up);
    let row = model.view.with_untracked(|v| v.listing.row(edge));
    match row {
        Some(row) if row.takes_cursor() => {
            let address = match row {
                Row::Undefined { end, .. } | Row::Padding { end, .. } if !up => end - 1,
                row => row.address(),
            };
            if model
                .anchor
                .get_untracked()
                .is_none_or(|(_, head)| head != address)
            {
                model.extend_selection(address);
            }
            if next != top
                && model
                    .anchor
                    .get_untracked()
                    .is_some_and(|(_, head)| head == address)
            {
                model.scroll_to(Position::at(next));
            }
        }
        _ if next != top => model.scroll_to(Position::at(next)),
        _ => {}
    }
}

/// Handles a primary press on row `data` at content `x`.
///
/// Returns `true` if a drag from the press may extend the selection.
fn press(listing: Listing, data: &RowData, x: f32, shift: bool) -> bool {
    let model = listing.model;
    if data.shape == Shape::Blank {
        return false;
    }
    if part(listing, data, x) == Part::Gutter {
        let slot = listing.window.get_untracked();
        if let Some(slot) = arrows::slot_of(&slot, data.index)
            && let Some(target) = arrows::target(&listing.pieces.get_untracked(), slot)
        {
            model.navigate(target);
            return false;
        }
    }
    if let Some(fold) = data.fold
        && part(listing, data, x) == Part::Fold
    {
        model.toggle_fold(fold.kind, fold.start);
        return false;
    }
    if data.shape == Shape::Function {
        model.select_function(data.address);
        return false;
    }
    // A row with a click range selects that whole range. A shift-click on a row that is not a gap
    // extends the selection instead.
    let gap = data.gap();
    if let Some(range) = data.click_range.clone()
        && (gap || !shift)
    {
        model.select_span(range);
        return !gap;
    }
    if !data.selectable {
        return false;
    }
    let address = address_at(listing, data, x);
    if shift {
        model.extend_selection(address);
    } else {
        model.select_address(address);
    }
    true
}

/// Returns the anchor for forms opened from the listing.
///
/// Anchors to the cursor row if it is on screen, or to the listing otherwise. Returns `None` if
/// there is no cursor row.
fn form_anchor(listing: Listing) -> Option<Anchor> {
    let area = Rect::of(listing.node)?;
    let model = listing.model;
    let viewport = listing.viewport.get_untracked();
    let row = model
        .view
        .with_untracked(|v| v.listing.item_row_for_address(v.selected_address()))?;
    let height = model.row_height_untracked();
    let item = viewport
        .y_of(row)
        .filter(|y| *y >= 0.0 && *y + height <= area.height)
        .map(|y| {
            let x = (listing.columns.get_untracked().address_x() * listing.scale.get_untracked()
                - model.left.get_untracked())
            .clamp(0.0, area.width);
            Rect {
                x: area.x + x,
                y: area.y + y,
                width: (area.width - x).max(1.0),
                height,
            }
        });
    Some(item.map_or(Anchor::Area(area), Anchor::Item))
}

// `view!`'s `if` and `for` take a closure expression, even around a named closure.
#[allow(clippy::redundant_closure)]
#[component]
pub fn LinearListing(model: ProgramModel) -> impl IntoView {
    install_stylesheet("kirin-listing", include_str!("listing.css"));
    let app = App::get();
    let node = NodeRef::new();
    let listing = Listing::new(model, node);
    let size = node.observe_border_size();
    // Each probe contains one hundred characters, so its width divided by 100 is one advance.
    let (small_probe, body_probe) = (NodeRef::new(), NodeRef::new());
    let (small_size, body_size) = (
        small_probe.observe_border_size(),
        body_probe.observe_border_size(),
    );
    let probed = RenderEffect::new(move |_| {
        let scale = node.scale().max(0.1);
        let advance = |size: Option<zgui::geom::Size<zgui::geom::DevicePx, zgui::geom::Device>>| {
            size.map_or(0.0, |s| s.width.0 / scale / 100.0)
        };
        let chars = (advance(small_size.get()), advance(body_size.get()));
        if listing.chars.get_untracked() != chars {
            listing.chars.set(chars);
        }
    });
    // Forms open at the cursor row. While the cursor is out of view, they open near the top of the
    // listing.
    if let Some(root) = model.root.get_value() {
        crate::widgets::popover::provide_anchor(root, move || form_anchor(listing));
    }
    let timers = Timers::current();
    // Motions run on this window's frame clock and stop when the listing unmounts.
    model.timers.set_value(timers.clone());
    on_cleanup_local(move || {
        model.scroll_motion.stop();
        model.settle_zoom();
    });

    // The size and scale of the listing are measured here, because every conversion from pixels to
    // rows needs them.
    let measured = RenderEffect::new(move |_| {
        let Some(size) = size.get() else {
            return;
        };
        let scale = node.scale().max(0.1);
        let geometry = Geometry {
            height: size.height.0 / scale,
            width: size.width.0 / scale,
            scale,
        };
        if model.geometry.get_untracked() != geometry {
            model.geometry.set(geometry);
        }
    });
    // A restore that waits for its row is retried whenever the listing changes.
    let waiting = RenderEffect::new(move |_| {
        model.listing.track();
        if model.scroll.with_untracked(|s| s.pending()) {
            model.restore_scroll();
        }
    });
    // After a presentation change or a linked selection, the cursor is brought into view once the
    // listing has a size. The saved horizontal offset is applied once the content width is known.
    let reveal = RenderEffect::new(move |_| {
        let geometry = model.geometry.get();
        if geometry.height <= 0.0 {
            return;
        }
        if model.reveal_pending.get() {
            model.reveal_pending.set(false);
            let viewport = model.viewport_untracked();
            let selected = model
                .view
                .with_untracked(|v| v.listing.row_for_address(v.selected_address()).unwrap_or(0));
            let distance = Position::at(selected).distance_from(viewport.top);
            if distance < 0.0 || distance >= viewport.whole_rows() as f64 {
                let address = model.selected_address();
                model
                    .view
                    .update(|v| v.navigation.current.viewport.linear_top = address);
                model.reveal_top();
            }
        }
        if model.left_pending.get() && model.width.with(|w| w.ready) {
            let left = model
                .view
                .with_untracked(|v| v.navigation.current.viewport.linear_left);
            model
                .left
                .set(if left.is_finite() { left.max(0.0) } else { 0.0 });
            model.left_pending.set(false);
        }
    });
    // Clear the text selection when the source changes (new program, knowledge, or comments
    // setting), since it references the old rows' text.
    let reset = RenderEffect::new(move |previous: Option<()>| {
        listing.source.track();
        if previous.is_some() {
            model.text.clear();
        }
    });
    on_cleanup_local(move || {
        drop(reset);
        drop(probed);
        drop(measured);
        drop(waiting);
        drop(reveal);
    });

    let pointer = StoredValue::new_local((0.0f32, 0.0f32));
    let ticking = StoredValue::new_local(None::<IntervalHandle>);
    let begin_drag = {
        let timers = timers.clone();
        move |position: (f32, f32)| {
            model.drag.set_value(Some(position));
            pointer.set_value(position);
            if let Some(timers) = &timers {
                let handle = timers.set_interval(Duration::from_millis(50), move || {
                    if model.drag.try_get_value().flatten().is_none() {
                        let _ = ticking.try_set_value(None);
                        return;
                    }
                    autoscroll(listing, pointer.get_value());
                });
                ticking.set_value(Some(handle));
            }
        }
    };
    let end_drag = move || {
        model.drag.set_value(None);
        ticking.set_value(None);
    };

    let on_pointer_down = {
        let begin_drag = begin_drag.clone();
        move |ev: &mut EventCx<'_, events::PointerDown>| {
            hover::dismiss(model);
            // A press stops a scroll that is still moving (e.g. a coast).
            model.scroll_motion.stop();
            // The pinned heading handles its own presses, so the listing ignores them.
            if listing.sticky.contains(ev.target) {
                return;
            }
            let (x, y) = (ev.position.x.0, ev.position.y.0);
            let Some((row, content_x)) = listing.hit(x, y) else {
                return;
            };
            let data = listing.data(row);
            match ev.button {
                Some(PointerButton::Secondary) => {
                    if data.shape == Shape::Blank {
                        // Space below the last row has no menu.
                        ev.stop_propagation();
                        listing.menu_address.set(None);
                    } else {
                        listing.menu_address.set(Some(data.address));
                        listing.menu_field.set(match &data.shape {
                            Shape::Field { path } => path.clone(),
                            _ => None,
                        });
                    }
                }
                Some(PointerButton::Primary)
                    if press(listing, &data, content_x, ev.modifiers.shift()) =>
                {
                    // The pointer is captured so that the drag keeps selecting and scrolling with
                    // the pointer past the edges of the listing until the release.
                    ev.capture_pointer();
                    begin_drag((x, y));
                }
                _ => {}
            }
        }
    };
    let on_pointer_move = move |ev: &mut EventCx<'_, events::PointerMove>| {
        let position = (ev.position.x.0, ev.position.y.0);
        if model.drag.get_value().is_none() {
            return;
        }
        pointer.set_value(position);
        drag_to(listing, position.0, position.1);
    };
    // The selection drag holds the pointer capture, so its release reaches the listing even outside
    // it. A text drag does not hold the capture. The drag ends when the pointer leaves the listing.
    let on_pointer_up = move |_: &mut EventCx<'_, events::PointerUp>| {
        model.text.end_drag();
        end_drag();
    };
    let on_pointer_cancel = move |_: &mut EventCx<'_, events::PointerCancel>| {
        model.text.end_drag();
        end_drag();
    };
    let on_pointer_leave = move |_: &mut EventCx<'_, events::PointerLeave>| {
        model.text.end_drag();
    };
    let on_double_click = move |ev: &mut EventCx<'_, events::DoubleClick>| {
        let Some((row, x)) = listing.hit(ev.position.x.0, ev.position.y.0) else {
            return;
        };
        let data = listing.data(row);
        // A double-click toggles the fold anywhere but on the chevron, because a press on the
        // chevron has already toggled it.
        match data.fold {
            Some(fold) if part(listing, &data, x) != Part::Fold => {
                model.toggle_fold(fold.kind, fold.start)
            }
            Some(_) => {}
            None if data.selectable && part(listing, &data, x) == Part::Address => {
                model.follow_at(data.address)
            }
            _ => {}
        }
    };
    let across = move |dx: f32| {
        let room = (listing.content_width.get_untracked() - viewport_width(model)).max(0.0);
        let left = (model.left.get_untracked() + dx).clamp(0.0, room);
        model.left.set(left);
        model.left_pending.set(false);
    };
    let on_wheel = move |ev: &mut EventCx<'_, events::Wheel>| {
        hover::dismiss(model);
        ev.prevent_default();
        let viewport = model.viewport_untracked();
        let line = viewport.row_height * crate::widgets::wheel::ROWS_PER_LINE;
        let delta = ev.delta.to_pixels(zgui::geom::CssPx(line));
        let (mut dx, mut dy) = (delta.width.0, delta.height.0);
        // Wheel steps ease, while touchpad scrolling follows the fingers 1:1.
        let stepped = crate::widgets::graph::motion::stepped(&ev.delta, (**ev).phase);
        if ev.modifiers.primary() {
            let anchor = node.window_bounds().map(|b| {
                let scale = node.scale().max(0.1);
                (
                    ev.position.x.0 - b.origin.x.0 / scale,
                    ev.position.y.0 - b.origin.y.0 / scale,
                )
            });
            let factor = Some(crate::widgets::wheel::zoom(&ev.delta));
            if stepped {
                model.zoom_by(factor, anchor);
            } else {
                model.zoom_now(factor, anchor);
            }
            return;
        }
        if ev.modifiers.shift() && dx == 0.0 {
            (dx, dy) = (dy, 0.0);
        }
        if stepped {
            if dy != 0.0 {
                model.scroll_smoothly(dy);
            }
        } else {
            // Fingers on the touchpad again stop a coast, even before they move.
            model.scroll_motion.stop();
            if dy != 0.0 {
                model.scroll_to(viewport.scrolled(dy));
            }
        }
        if dx != 0.0 {
            across(dx);
        }
        if !stepped && let Some(coast) = model.inertia.follow((**ev).phase, [dx, dy], ev.timestamp)
        {
            model.coast(coast, across);
        }
    };
    let on_pinch = move |ev: &mut EventCx<'_, events::Pinch>| {
        if (**ev).phase == zgui::vocab::PinchPhase::Moved && ev.delta != 0.0 {
            let anchor = node.window_bounds().map(|b| {
                let scale = node.scale().max(0.1);
                (
                    ev.position.x.0 - b.origin.x.0 / scale,
                    ev.position.y.0 - b.origin.y.0 / scale,
                )
            });
            let factor = (1.0 + ev.delta).clamp(0.1, 10.0) as f32;
            model.zoom_now(Some(factor), anchor);
        }
        ev.prevent_default();
        ev.stop_propagation();
    };

    let keyed = move || {
        let rows = listing.rows.get();
        let generation = rows.generation;
        rows.rows
            .iter()
            .map(|row| (generation, Arc::clone(row)))
            .collect::<Vec<_>>()
    };
    let minimap = move || app.prefs.values.with(|p| p.linear_minimap);
    let viewport = listing.viewport;
    let laid_out_width = move || {
        Some(format!(
            "max(100%, {}px)",
            listing.content_width.get() / listing.scale.get()
        ))
    };
    view! {
        ContextMenu {
            ContextMenuTrigger(class = "kl-menu-area") {
                box(
                    node_ref = node,
                    class = "kl-listing",
                    style = move || Some(listing.columns.get().variables()),
                    on:pointer_down = on_pointer_down,
                    on:pointer_move = on_pointer_move,
                    on:pointer_up = on_pointer_up,
                    on:pointer_cancel = on_pointer_cancel,
                    on:pointer_leave = on_pointer_leave,
                    on:double_click = on_double_click,
                    on:wheel = on_wheel,
                    on:pinch = on_pinch
                ) {
                    box(
                        class = "kl-content",
                        // The rows are laid out at the layout zoom and scaled to the zoom shown so
                        // that the box fills the listing once scaled. The horizontal scroll is in
                        // on-screen pixels.
                        style:transform = move || {
                            let scale = listing.scale.get();
                            // A horizontal shift off the device pixel grid makes zgui restyle the
                            // rows and raster their text again in every frame where the shift
                            // changes.
                            let device = model.geometry.with(|g| g.scale).max(0.1);
                            let left = (model.left.get() * device).round() / device;
                            Some(format!("scale({scale}) translateX({}px)", -left / scale))
                        },
                        style:width = move || Some(format!("{}%", 100.0 / listing.scale.get())),
                        style:height = move || Some(format!("{}%", 100.0 / listing.scale.get())),
                        style:min-width = laid_out_width
                    ) {
                        column(
                            class = "kl-rows",
                            style:transform = move || Some(format!("translateY({}px)", -listing.laid_out.with(|v| v.offset()))),
                            style:min-width = laid_out_width
                        ) {
                            for item in move || keyed(), key = |item: &(u64, Arc<RowData>)| (item.0, item.1.index) {
                                ListingRow(listing = listing, data = Arc::clone(&item.1))
                            }
                        }
                        Gutter(listing = listing)
                        Sticky(listing = listing)
                    }
                    if move || minimap() {
                        Minimap(model = model, viewport = viewport)
                    } else {
                        VerticalScrollbar(model = model, viewport = viewport)
                    }
                    HorizontalScrollbar(model = model, content = listing.content_width)
                    text(node_ref = small_probe, class = "kl-probe kl-probe-small") {{"0".repeat(100)}}
                    text(node_ref = body_probe, class = "kl-probe") {{"0".repeat(100)}}
                }
            }
            ContextMenuContent {
                ListingMenu(
                    model = model,
                    address = listing.menu_address.get_untracked(),
                    field = listing.menu_field.get_untracked()
                )
            }
        }
    }
}

/// Returns the width of the rows area, which excludes the minimap while it is shown.
fn viewport_width(model: ProgramModel) -> f32 {
    let geometry = model.geometry.get_untracked();
    let minimap = App::get().prefs.values.with_untracked(|p| p.linear_minimap);
    geometry.width - if minimap { super::minimap::WIDTH } else { 0.0 }
}
