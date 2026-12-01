//! Unclassified rows as hex-editor cells: every byte, in both the hex and the
//! text column, is a cursor position. Rows are 16-byte aligned, so a byte's
//! column is its address's low nibble; partial rows leave their missing
//! columns blank.
use super::ProgramPanel;
use gpui_kit::{component::ActiveTheme, prelude::FluentBuilder, *};
use kirin_domain::{Selection, program::Program};

pub(super) struct Cells<'a> {
    pub program: &'a Program,
    pub start: u64,
    pub end: u64,
    pub selection: &'a Selection,
    pub cursor: u64,
    pub view: WeakEntity<ProgramPanel>,
}

impl Cells<'_> {
    /// The hex column: `width` is the whole column, divided into 16 cells.
    pub fn hex(&self, width: Pixels, cx: &App) -> Div {
        self.column("raw-hex", width / 16., cx, |byte| match byte {
            Some(byte) => format!("{byte:02x}"),
            None => "??".into(),
        })
    }
    /// The text column, one cell per byte.
    pub fn text(&self, cell: Pixels, cx: &App) -> Div {
        self.column("raw-text", cell, cx, |byte| {
            match byte {
                Some(byte) if byte.is_ascii_graphic() || byte == b' ' => byte as char,
                Some(_) => '.',
                None => '?',
            }
            .to_string()
        })
    }
    fn column(
        &self,
        id: &'static str,
        cell: Pixels,
        cx: &App,
        text: impl Fn(Option<u8>) -> String,
    ) -> Div {
        let mut row = div().flex().flex_shrink_0().w(cell * 16.);
        let line = self.start & !15;
        for address in line..self.end {
            if address < self.start {
                row = row.child(div().w(cell).flex_shrink_0());
                continue;
            }
            let selected = self.selection.is_range() && self.selection.contains(address);
            let cursor = address == self.cursor;
            let down = self.view.clone();
            let drag = self.view.clone();
            row = row.child(
                div()
                    .id((id, address))
                    .w(cell)
                    .flex_shrink_0()
                    .flex()
                    .justify_center()
                    .rounded(px(2.))
                    .border_1()
                    .border_color(if cursor {
                        cx.theme().primary
                    } else {
                        transparent_black()
                    })
                    .when(selected || cursor, |cell| cell.bg(cx.theme().selection))
                    .when(selected || cursor, |cell| {
                        cell.text_color(cx.theme().foreground)
                    })
                    .child(text(self.program.byte_at(address)))
                    .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                        cx.stop_propagation();
                        let _ = down.update(cx, |panel, cx| {
                            window.focus(&panel.focus, cx);
                            panel.begin_row_drag(event.position, window, cx);
                            if event.modifiers.shift {
                                panel.extend_selection(address, cx);
                            } else {
                                panel.select_address(address, cx);
                            }
                        });
                    })
                    .on_mouse_move(move |event, _, cx| {
                        if event.pressed_button != Some(MouseButton::Left) {
                            return;
                        }
                        let _ = drag.update(cx, |panel, cx| {
                            let dragging = panel
                                .row_drag
                                .is_some_and(|start| (event.position - start).magnitude() > 3.);
                            // The auto-scroll tick owns the edge bands.
                            let bounds = panel.linear_bounds;
                            let edge = event.position.y < bounds.top() + px(24.)
                                || event.position.y > bounds.bottom() - px(24.);
                            if dragging
                                && !edge
                                && panel
                                    .selection_anchor
                                    .is_none_or(|(_, head)| head != address)
                            {
                                panel.extend_selection(address, cx);
                            }
                        });
                        cx.stop_propagation();
                    }),
            );
        }
        row
    }
}
