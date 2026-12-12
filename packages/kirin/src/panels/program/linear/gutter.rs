//! The gutter draws the branch arrows over the rows on screen.
//!
//! The gutter draws on three canvases, one per arrow colour, so that the theme can set each colour
//! in CSS.

use zgui::elements::kurbo::{BezPath, Rect, Shape as _};
use zgui::prelude::*;

use super::arrows::{self, Frame, Tone};
use super::state::Listing;

fn frame(listing: Listing) -> Frame {
    let viewport = listing.laid_out.get();
    let columns = listing.columns.get();
    Frame {
        zoom: columns.zoom,
        scale: listing.model.geometry.with(|g| g.scale),
        row_height: viewport.row_height,
        first_top: -viewport.offset(),
        first_row: listing.window.with(|w| w.start),
        width: columns.gutter_width(),
    }
}

fn layer(listing: Listing, tone: Tone, class: &'static str) -> impl IntoView {
    zgui::elements::canvas()
        .class("kl-gutter")
        .class(class)
        .draw(move |cx| {
            let frame = frame(listing);
            let pieces = listing.pieces.get();
            arrows::paint(cx.scene, arrows::outline(&pieces, tone, frame));
        })
}

/// Draws the right edge of the gutter.
///
/// The edge also marks the rows where the arrow at the cursor starts or ends.
fn edge(listing: Listing) -> impl IntoView {
    let edge = zgui::elements::canvas()
        .class("kl-gutter kl-gutter-edge")
        .draw(move |cx| {
            let frame = frame(listing);
            let x = f64::from(frame.width - 1.0 / frame.scale);
            let mut path = BezPath::new();
            path.extend(
                Rect::new(
                    x,
                    0.0,
                    x + f64::from(1.0 / frame.scale),
                    f64::from(cx.size.height.0),
                )
                .path_elements(0.1),
            );
            arrows::paint(cx.scene, path);
        });
    let ends = zgui::elements::canvas()
        .class("kl-gutter kl-gutter-active")
        .draw(move |cx| {
            let frame = frame(listing);
            let pieces = listing.pieces.get();
            let mut path = BezPath::new();
            let width = (2.0 * frame.scale).round().max(1.0) / frame.scale;
            for piece in pieces.iter().filter(|p| {
                p.active
                    && !matches!(
                        p.segment,
                        kirin_app::program_view::linear::branch_arrows::Segment::Through
                    )
            }) {
                let top = frame.first_top + piece.slot as f32 * frame.row_height;
                path.extend(
                    Rect::new(
                        f64::from(frame.width - width),
                        f64::from(top),
                        f64::from(frame.width),
                        f64::from(top + frame.row_height),
                    )
                    .path_elements(0.1),
                );
            }
            arrows::paint(cx.scene, path);
        });
    (edge, ends)
}

// `view!`'s `if` and `for` take a closure expression, even around a named closure.
#[allow(clippy::redundant_closure)]
#[component]
pub fn Gutter(listing: Listing) -> impl IntoView {
    let shown = move || listing.columns.with(|c| c.gutter);
    view! {
        if move || shown() {
            {edge(listing)}
            {layer(listing, Tone::Forward, "kl-gutter-forward")}
            {layer(listing, Tone::Backward, "kl-gutter-backward")}
            {layer(listing, Tone::Active, "kl-gutter-active")}
        }
    }
}
