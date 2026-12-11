//! Draws the sticky section heading.
//!
//! At the top of the listing, the heading of the current function or headed run stays pinned once
//! its own row starts to scroll out of view, and the end of the section pushes it up, like CSS
//! `position: sticky`. It is drawn from the same viewport as the rows, so it moves with them
//! however the listing is scrolled.

use std::sync::Arc;

use kirin_app::program_view::linear::Row;
use zgui::prelude::*;

use super::content::Shape;
use super::row::ListingRowProps;
use super::state::Listing;
use super::viewport::Position;

// `view!`'s `if` and `for` take a closure expression, even around a named closure.
#[allow(clippy::redundant_closure)]
#[component]
pub fn Sticky(listing: Listing) -> impl IntoView {
    let model = listing.model;
    // The pinned heading's row and where its section ends.
    let pinned = Memo::new(move |_| {
        let top = listing.viewport.with(|v| v.top);
        if top.row() == 0 && top.fraction() == 0.0 {
            return None;
        }
        let source = listing.source.get();
        // Only a heading row is pinned: a function the listing shows no heading for yet (its
        // bytes not decoded) has none to pin.
        kirin_app::program_view::linear::sticky::heading(
            &source.program,
            &source.listing,
            top.row(),
        )
        .filter(|(heading, _)| {
            matches!(
                source.listing.row(*heading),
                Some(Row::Function { .. } | Row::Gap { .. } | Row::Region { .. })
            )
        })
    });
    let push = move || {
        let Some((_, end)) = pinned.get() else {
            return Some("0px".to_owned());
        };
        let viewport = listing.laid_out.get();
        let below = Position::at(end).distance_from(viewport.top) * f64::from(viewport.row_height)
            - f64::from(viewport.row_height);
        Some(format!("{}px", below.min(0.0)))
    };
    let heading = move || {
        let generation = listing.rows.with(|r| r.generation);
        pinned
            .get()
            .map(|(row, _)| (generation, row))
            .into_iter()
            .collect::<Vec<_>>()
    };
    view! {
        for item in move || heading(), key = |item: &(u64, u64)| *item {
            box(
                node_ref = listing.sticky,
                class = "kl-sticky",
                style:top = push,
                // Presses belong to the heading, not the row beneath it; the wheel still scrolls.
                on:pointer_down = move |ev| {
                    let data = listing.data(item.1);
                    if ev.button == Some(PointerButton::Secondary) {
                        // The menu opens for the heading (the area around the listing opens it).
                        listing.menu_address.set(Some(data.address));
                        listing.menu_field.set(None);
                        return;
                    }
                    if ev.button != Some(PointerButton::Primary) {
                        return;
                    }
                    ev.stop_propagation();
                    model.focus();
                    match data.shape {
                        Shape::Function => model.select_function(data.address),
                        _ => {
                            if let Some(range) = data.click_range.clone() {
                                model.select_span(range);
                            }
                        }
                    }
                },
                on:double_click = move |ev| ev.stop_propagation()
            ) {
                ListingRow(listing = listing, data = Arc::clone(&listing.data(item.1)), sticky = true)
            }
        }
    }
}
