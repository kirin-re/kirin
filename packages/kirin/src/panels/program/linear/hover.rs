//! Hover cards that preview operand targets and the references behind Xrefs counts.
//!
//! The listing shows one card at a time. A card appears once the pointer rests on its source
//! for a moment. When the pointer leaves the source, the card hides after a short delay, unless the
//! pointer moves onto the card first. The rows of the card are coloured like code, and clicking a
//! line that has an address navigates to it. The card closes when the pointer leaves it, or on any
//! press or wheel outside it.

use std::time::Duration;

use kirin_app::program_view::linear::preview;
use zgui::prelude::*;
use zgui::reactive::RenderEffect;

use crate::panels::program::Boxed;

use super::content::Span;
use crate::panels::program::model::{Hover, ProgramModel};

/// Time that the pointer must rest on a source before its card appears.
const DELAY: Duration = Duration::from_millis(450);
/// Time that the card remains after the pointer leaves its source. The pointer needs this time to
/// reach the card.
const GRACE: Duration = Duration::from_millis(300);
/// Maximum number of listing rows that a card previews.
const LINES: usize = 8;

/// Starts a preview of `address` for the text at `area`, or keeps the preview already shown.
///
/// `area` is x, y, width, and height in window CSS pixels. The card opens below `area` and hides
/// when the pointer leaves `area`.
pub fn start(
    model: ProgramModel,
    timers: Option<Timers>,
    address: u64,
    references: bool,
    area: (f32, f32, f32, f32),
) {
    let (x, y) = (area.0, area.1 + area.3);
    let area = (area.2 > 0.0).then_some(area);
    let current = model.hover.get_untracked();
    if let Some(hover) = &current {
        if hover.address == address && hover.references == references {
            // The pointer is still on this source. Cancel any pending hide, and leave any pending
            // show running.
            if hover.visible {
                model.hover_timer.set_value(None);
            }
            if hover.area != area {
                model.hover.update(|h| {
                    if let Some(h) = h {
                        h.area = area
                    }
                });
            }
            return;
        }
        // While the pointer is in the card, a preview of another target does not replace it.
        if hover.entered {
            return;
        }
    }
    model.hover.set(Some(Hover {
        address,
        references,
        x,
        y,
        area,
        visible: false,
        entered: false,
    }));
    let Some(timers) = timers else {
        return;
    };
    let handle = timers.set_timeout(DELAY, move || {
        let _ = model.hover.try_update(|hover| {
            if let Some(hover) = hover
                && hover.address == address
                && hover.references == references
            {
                hover.visible = true;
            }
        });
    });
    model.hover_timer.set_value(Some(handle));
}

/// Handles the pointer leaving the text that a card describes.
///
/// A visible card waits a moment for the pointer to reach it.
pub fn leave(model: ProgramModel, timers: Option<Timers>) {
    let Some(hover) = model.hover.get_untracked() else {
        return;
    };
    if !hover.visible {
        dismiss(model);
        return;
    }
    if hover.entered || model.hover_timer.with_value(Option::is_some) {
        return;
    }
    let Some(timers) = timers else {
        dismiss(model);
        return;
    };
    let handle = timers.set_timeout(GRACE, move || {
        if model
            .hover
            .try_with_untracked(|h| h.as_ref().is_some_and(|h| !h.entered))
            == Some(true)
        {
            dismiss(model);
        }
    });
    model.hover_timer.set_value(Some(handle));
}

/// Handles a pointer move to `(x, y)`.
///
/// Treats moving outside the card text area as leaving the source.
pub fn moved(model: ProgramModel, timers: Option<Timers>, x: f32, y: f32) {
    let outside = model.hover.with_untracked(|hover| {
        hover.as_ref().is_some_and(|h| {
            !h.entered
                && h.area.is_some_and(|(left, top, width, height)| {
                    x < left || x > left + width || y < top || y > top + height
                })
        })
    });
    if outside {
        leave(model, timers);
    }
}

/// Closes the card now.
pub fn dismiss(model: ProgramModel) {
    let _ = model.hover_timer.try_set_value(None);
    if model.hover.try_with_untracked(Option::is_some) == Some(true) {
        model.hover.set(None);
    }
}

/// Shows the hover card while one is visible, placed at its position within `node`.
#[component]
pub fn PreviewCard(model: ProgramModel, node: NodeRef) -> impl IntoView {
    let shown = Memo::new(move |_| model.hover.get().filter(|h| h.visible));
    let card_node = NodeRef::new();
    // While the card is shown, a press or a wheel outside it closes the card. The listeners are on
    // the root of the window in the capture phase so that no element beneath can stop the event
    // first.
    let guards = StoredValue::new_local(Vec::<ListenerGuard>::new());
    let outside = RenderEffect::new(move |_| {
        let visible = shown.with(Option::is_some);
        guards.set_value(Vec::new());
        if !visible {
            return;
        }
        let Some(root) = node.window_root() else {
            return;
        };
        let pressed = root.listen(events::POINTER_DOWN, ListenerOptions::CAPTURE, move |ev| {
            if !card_node.contains(ev.target) {
                dismiss(model);
            }
        });
        let wheeled = root.listen(events::WHEEL, ListenerOptions::CAPTURE, move |ev| {
            if !card_node.contains(ev.target) {
                dismiss(model);
            }
        });
        guards.set_value(pressed.into_iter().chain(wheeled).collect());
    });
    on_cleanup_local(move || {
        drop(outside);
        let _ = guards.try_set_value(Vec::new());
    });
    let card = move || {
        let hover = shown.get()?;
        let program = model.program_untracked();
        let knowledge = crate::project::knowledge::snapshot(&program.image);
        let (listing, references) = model
            .view
            .with_untracked(|v| (v.listing.clone(), v.references.clone()));
        let pcode = (model.representation.get_untracked()
            == kirin_app::pcode::Representation::Pcode)
            .then(|| {
                crate::App::get()
                    .hub
                    .pcode_for_untracked(&program.image, program.revision)
            })
            .flatten();
        let preview = if hover.references {
            preview::references(
                &program,
                knowledge.as_deref(),
                &listing,
                pcode.as_deref(),
                &references,
                hover.address,
                LINES,
            )
        } else {
            preview::target(
                &program,
                knowledge.as_deref(),
                &listing,
                pcode.as_deref(),
                hover.address,
                LINES,
            )
        };
        let (left, top) = match node.window_bounds() {
            Some(bounds) => {
                let scale = node.scale().max(0.1);
                (
                    (hover.x - bounds.origin.x.0 / scale).max(8.0),
                    (hover.y - bounds.origin.y.0 / scale).max(0.0),
                )
            }
            None => (hover.x, hover.y),
        };
        let lines = preview
            .lines
            .into_iter()
            .map(|line| {
                let parts = split(&line.text);
                match line.address {
                    Some(address) => view! {
                        control(
                            class = "kl-hover-line kl-hover-link",
                            on:click = move |_| {
                                dismiss(model);
                                model.focus();
                                model.navigate(address);
                            }
                        ) {{parts}}
                    }
                    .boxed(),
                    None => view! { box(class = "kl-hover-line kl-muted") {{parts}} }.boxed(),
                }
            })
            .collect::<Vec<_>>();
        Some(view! {
            column(
                node_ref = card_node,
                class = "kl-hover-card",
                style:left = format!("{left}px"),
                style:top = format!("{top}px"),
                on:pointer_down = move |ev| ev.stop_propagation(),
                on:wheel = move |ev| ev.stop_propagation(),
                on:pointer_enter = move |_| {
                    model.hover_timer.set_value(None);
                    model.hover.update(|h| if let Some(h) = h { h.entered = true });
                },
                on:pointer_leave = move |_| dismiss(model)
            ) {
                text(class = "kl-hover-title") {{preview.title}}
                column(class = "kl-hover-lines") {{lines}}
            }
        })
    };
    view! { {card} }
}

fn split(line: &kirin_app::assembly::Line) -> Vec<AnyView> {
    super::content::line_spans(line)
        .into_iter()
        .map(|Span { text, kind, .. }| {
            view! { text(class = super::row::token_class(kind)) {{text}} }.boxed()
        })
        .collect()
}
