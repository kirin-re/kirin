//! Hover cards that preview an operand's target or the references behind an Xrefs count.
//!
//! Each view has a single card, which appears once the pointer rests for a moment. When the pointer
//! leaves the thing the card describes, the card hides after a short delay, unless the pointer
//! moves onto the card. The card's rows are highlighted like code and navigate when clicked. The
//! card closes when the pointer leaves it, or on any press or wheel outside it.

use std::time::Duration;

use kirin_app::program_view::linear::preview;
use zgui::prelude::*;
use zgui::reactive::RenderEffect;

use crate::panels::program::Boxed;

use super::content::Span;
use crate::panels::program::model::{Hover, ProgramModel};

const DELAY: Duration = Duration::from_millis(450);
/// Time the card stays after the pointer leaves its source, so the pointer can reach it.
const GRACE: Duration = Duration::from_millis(300);
const LINES: usize = 8;

/// Starts (or keeps) a preview of `address` for the text at `area`.
///
/// `area` is x, y, width and height in window CSS pixels. The card goes below it, and the pointer
/// leaving the text hides the card.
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
            // Still on it: a pending hide is called off; a pending show keeps its delay.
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
        // A card the pointer is in keeps it, whatever lies beneath.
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

/// Handles the pointer leaving what the card describes: a visible card waits a moment for it to
/// arrive.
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

/// Handles the pointer moving to `(x, y)`: leaving the text a card describes hides it.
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

/// Shows the card while one is shown, positioned in the listing whose window position is `origin`.
#[component]
pub fn PreviewCard(model: ProgramModel, node: NodeRef) -> impl IntoView {
    let shown = Memo::new(move |_| model.hover.get().filter(|h| h.visible));
    let card_node = NodeRef::new();
    // While the card shows, a press or a wheel anywhere else in the window closes it: listeners
    // on the window's root, in the capture phase, so nothing beneath can keep it open.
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
        let preview = if hover.references {
            preview::references(
                &program,
                knowledge.as_deref(),
                &listing,
                &references,
                hover.address,
                LINES,
            )
        } else {
            preview::target(
                &program,
                knowledge.as_deref(),
                &listing,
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
