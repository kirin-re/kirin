//! Delayed hover previews in the linear listing: an operand's target, or the
//! references behind an Xrefs count. One card per panel; it appears after a
//! short rest. Leaving what it describes hides it after a moment, unless the
//! pointer reaches the card: its rows are syntax-highlighted and navigate on
//! click, and it closes once the pointer leaves it.
use super::ProgramPanel;
use gpui_kit::component::{ActiveTheme, ElementExt as _};
use gpui_kit::*;
use std::{cell::Cell, rc::Rc, time::Duration};

const DELAY: Duration = Duration::from_millis(450);
/// How long the card outlasts the pointer leaving its source, to reach it.
const GRACE: Duration = Duration::from_millis(300);
const LINES: usize = 8;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Target,
    References,
}

/// What to preview: the address and kind, the hovered link's text bounds (none
/// for buttons, which report leaving), and where the card goes.
pub(crate) type Item = (u64, Kind, Option<Bounds<Pixels>>, Point<Pixels>);

pub(crate) struct Hover {
    address: u64,
    kind: Kind,
    /// The hovered text, for links; the pointer leaving it hides the card.
    /// Buttons report leaving themselves.
    area: Option<Bounds<Pixels>>,
    anchor: Point<Pixels>,
    visible: bool,
    /// The card as last painted.
    card: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// The pointer has entered the card: leaving it closes the card.
    entered: bool,
    _delay: Task<()>,
    _hide: Option<Task<()>>,
}

impl Hover {
    fn over_card(&self, position: Point<Pixels>) -> bool {
        self.card
            .get()
            .is_some_and(|card| card.dilate(px(4.)).contains(&position))
    }
}

impl ProgramPanel {
    /// Start (or keep) a preview of `address`, or end the current one.
    pub(crate) fn hover(
        &mut self,
        item: Option<Item>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((address, kind, area, anchor)) = item else {
            // A visible card waits a moment for the pointer to reach it.
            let Some(hover) = &mut self.hover_preview else {
                return;
            };
            if !hover.visible {
                self.hover_preview = None;
                return;
            }
            if hover.entered || hover._hide.is_some() {
                return;
            }
            hover._hide = Some(cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(GRACE).await;
                let _ = this.update_in(cx, |this, window, cx| {
                    let position = window.mouse_position();
                    if let Some(hover) = &mut this.hover_preview {
                        hover._hide = None;
                        if hover.over_card(position) {
                            hover.entered = true;
                        } else {
                            this.dismiss_hover(cx);
                        }
                    }
                });
            }));
            return;
        };
        if let Some(hover) = &mut self.hover_preview
            && hover.address == address
            && hover.kind == kind
        {
            hover.area = area;
            hover._hide = None;
            return;
        }
        // A card the pointer is in keeps it, whatever lies beneath.
        if self
            .hover_preview
            .as_ref()
            .is_some_and(|hover| hover.entered)
        {
            return;
        }
        let delay = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(DELAY).await;
            let _ = this.update(cx, |this, cx| {
                if let Some(hover) = &mut this.hover_preview
                    && hover.address == address
                    && hover.kind == kind
                {
                    hover.visible = true;
                    cx.notify();
                }
            });
        });
        let shown = self
            .hover_preview
            .replace(Hover {
                address,
                kind,
                area,
                anchor,
                visible: false,
                card: Rc::default(),
                entered: false,
                _delay: delay,
                _hide: None,
            })
            .is_some_and(|hover| hover.visible);
        if shown {
            cx.notify();
        }
    }

    /// Close the card now.
    pub(crate) fn dismiss_hover(&mut self, cx: &mut Context<Self>) {
        if self.hover_preview.take().is_some_and(|hover| hover.visible) {
            cx.notify();
        }
    }

    /// Pointer movement: entering the card keeps it; leaving the card, or a
    /// link's text for the card's source, ends it.
    pub(super) fn hover_moved(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(hover) = &mut self.hover_preview else {
            return;
        };
        if hover.visible && hover.over_card(position) {
            hover.entered = true;
            hover._hide = None;
            return;
        }
        if hover.entered {
            self.dismiss_hover(cx);
        } else if hover.area.is_some_and(|area| !area.contains(&position)) {
            self.hover(None, window, cx);
        }
    }

    /// A press or scroll at `position`: inside the card it is the card's.
    fn hover_pressed(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        if !self
            .hover_preview
            .as_ref()
            .is_some_and(|hover| hover.visible && hover.over_card(position))
        {
            self.dismiss_hover(cx);
        }
    }

    /// The visible preview card, drawn above everything at its anchor.
    pub(super) fn hover_card(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let hover = self.hover_preview.as_ref().filter(|hover| hover.visible)?;
        let program = &self.view.program;
        let knowledge = crate::project::knowledge::snapshot(&program.image, cx);
        let preview = match hover.kind {
            Kind::Target => kirin_application::program_view::preview::target(
                program,
                knowledge.as_deref(),
                &self.view.listing,
                hover.address,
                LINES,
            ),
            Kind::References => kirin_application::program_view::preview::references(
                program,
                knowledge.as_deref(),
                &self.view.listing,
                &self.view.references,
                hover.address,
                LINES,
            ),
        };
        let card = hover.card.clone();
        let rows: Vec<AnyElement> = preview
            .lines
            .into_iter()
            .enumerate()
            .map(|(index, line)| {
                let text = crate::widgets::assembly_style::render(line.text, cx);
                let row = div()
                    .id(("listing-hover-line", index))
                    .px_1()
                    .mx_neg_1()
                    .rounded_sm()
                    .text_ellipsis()
                    .overflow_hidden()
                    .child(text);
                match line.address {
                    Some(address) => row
                        .cursor_pointer()
                        .hover(|row| row.bg(cx.theme().accent))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.dismiss_hover(cx);
                            window.focus(&this.focus, cx);
                            this.navigate(address, cx);
                        }))
                        .into_any_element(),
                    None => row
                        .text_color(cx.theme().muted_foreground)
                        .into_any_element(),
                }
            })
            .collect();
        let theme = cx.theme();
        Some(
            deferred(
                anchored()
                    .position(hover.anchor)
                    .snap_to_window_with_margin(px(8.))
                    .child(
                        div()
                            .id("listing-hover-preview")
                            .on_prepaint(move |bounds, _, _| card.set(Some(bounds)))
                            .occlude()
                            .mt_1()
                            .max_w(px(560.))
                            .px_3()
                            .py_2()
                            .rounded_md()
                            .border_1()
                            .border_color(theme.border)
                            .bg(theme.popover)
                            .text_color(theme.popover_foreground)
                            .shadow_md()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(preview.title),
                            )
                            .child(
                                div()
                                    .font_family(cx.theme().mono_font_family.clone())
                                    .text_xs()
                                    .whitespace_nowrap()
                                    .overflow_hidden()
                                    .flex()
                                    .flex_col()
                                    .children(rows),
                            ),
                    ),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }
}

/// Window-level capture listeners that close the preview: the pointer leaving
/// a link or the card, and any click or scroll outside the card. Capture phase, so rows and the graph
/// canvas that stop propagation cannot keep a stale card open.
pub(super) fn listeners(view: WeakEntity<ProgramPanel>) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |_, _, window, _| {
            let moved = view.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture {
                    let _ =
                        moved.update(cx, |this, cx| this.hover_moved(event.position, window, cx));
                }
            });
            let pressed = view.clone();
            window.on_mouse_event(move |event: &MouseDownEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture {
                    let _ = pressed.update(cx, |this, cx| this.hover_pressed(event.position, cx));
                }
            });
            let scrolled = view.clone();
            window.on_mouse_event(move |event: &ScrollEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture {
                    let _ = scrolled.update(cx, |this, cx| this.hover_pressed(event.position, cx));
                }
            });
        },
    )
    .absolute()
    .size_0()
}
