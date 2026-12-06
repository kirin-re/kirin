//! Unclassified rows as hex-editor cells, painted one column at a time.

use super::ProgramPanel;
use gpui_kit::{component::ActiveTheme, *};
use kirin_core::{Selection, program::Program};

pub(super) struct Cells<'a> {
    pub program: &'a Program,
    pub start: u64,
    pub end: u64,
    pub selection: &'a Selection,
    pub cursor: u64,
    pub view: WeakEntity<ProgramPanel>,

    /// If true, the row controls a fold, and a double-click goes to the row to toggle it.
    pub folds: bool,
}

impl Cells<'_> {
    /// Renders the row as hexadecimal bytes across `width`.
    pub fn hex(&self, width: Pixels, _cx: &App) -> impl IntoElement + use<> {
        self.column(width / 16., |byte| match byte {
            Some(byte) => format!("{byte:02x}").into(),
            None => "??".into(),
        })
    }

    /// Renders the row as text, with a dot for bytes outside printable ASCII.
    pub fn text(&self, cell: Pixels, _cx: &App) -> impl IntoElement + use<> {
        self.column(cell, |byte| match byte {
            Some(byte) if byte.is_ascii_graphic() || byte == b' ' => {
                (byte as char).to_string().into()
            }
            Some(_) => ".".into(),
            None => "?".into(),
        })
    }

    fn column(&self, width: Pixels, text: impl Fn(Option<u8>) -> SharedString) -> Column {
        let first = self.start & !15;
        let cells = (self.start..self.end)
            .map(|address| Cell {
                index: (address - first) as usize,
                text: text(self.program.byte_at(address)),
                selected: self.selection.is_range() && self.selection.contains(address),
                cursor: address == self.cursor,
            })
            .collect();
        Column {
            start: self.start,
            end: self.end,
            width,
            cells,
            view: self.view.clone(),
            folds: self.folds,
        }
    }
}

struct Cell {
    index: usize,
    text: SharedString,
    selected: bool,
    cursor: bool,
}
struct Column {
    start: u64,
    end: u64,
    width: Pixels,
    cells: Vec<Cell>,
    view: WeakEntity<ProgramPanel>,
    folds: bool,
}

/// Returns the address of the cell at `x` in a 16-byte row covering `start..end`.
///
/// Partial rows leave their absent bytes blank in both columns, so `x` over a blank cell
/// returns `None`.
fn address_at(start: u64, end: u64, x: f32, width: f32) -> Option<u64> {
    if !x.is_finite() || !width.is_finite() || x < 0. || width <= 0. {
        return None;
    }

    // Compare the same rounded boundaries used when painting. Dividing a
    // boundary by a fractional width can round down into the previous cell.
    let mut low = 0u64;
    let mut high = 16u64;

    while low < high {
        let middle = (low + high).div_ceil(2);
        if x >= width * middle as f32 {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    let index = low;
    let address = (start & !15).checked_add(index)?;
    (index < 16 && address >= start && address < end).then_some(address)
}

impl Element for Column {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;
    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = (self.width * 16.).into();
        style.size.height = (window.line_height() + px(2.)).into();
        style.flex_shrink = 0.;
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        _: &mut App,
    ) -> Hitbox {
        window.insert_hitbox(bounds, HitboxBehavior::Normal)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        hitbox: &mut Hitbox,
        window: &mut Window,
        cx: &mut App,
    ) {
        let style = window.text_style();
        let size = style.font_size.to_pixels(window.rem_size());
        let line_height = style.line_height_in_pixels(window.rem_size());

        for cell in &self.cells {
            let origin = bounds.origin + point(self.width * cell.index, px(0.));
            let selected = cell.selected || cell.cursor;

            if selected {
                window.paint_quad(quad(
                    Bounds::new(origin, gpui_kit::size(self.width, bounds.size.height)),
                    px(2.),
                    cx.theme().selection,
                    if cell.cursor { px(1.) } else { px(0.) },
                    cx.theme().primary,
                    BorderStyle::default(),
                ));
            }
            let mut run = style.to_run(cell.text.len());

            if selected {
                run.color = cx.theme().foreground;
            }
            let line = window
                .text_system()
                .shape_line(cell.text.clone(), size, &[run], None);
            let text_origin = origin + point((self.width - line.width) / 2., px(1.));
            let _ = line.paint(text_origin, line_height, TextAlign::Left, None, window, cx);
        }
        let (start, end, width, folds) = (self.start, self.end, f32::from(self.width), self.folds);
        let down = self.view.clone();
        let down_hitbox = hitbox.clone();
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble
                || event.button != MouseButton::Left
                || !down_hitbox.is_hovered(window)
                || (folds && event.click_count == 2)
            {
                return;
            }
            let Some(address) = address_at(
                start,
                end,
                f32::from(event.position.x - bounds.left()),
                width,
            ) else {
                return;
            };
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
        });
        let drag = self.view.clone();
        let drag_hitbox = hitbox.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble
                || event.pressed_button != Some(MouseButton::Left)
                || !drag_hitbox.is_hovered(window)
            {
                return;
            }
            let Some(address) = address_at(
                start,
                end,
                f32::from(event.position.x - bounds.left()),
                width,
            ) else {
                return;
            };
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
        });
    }
}

#[cfg(test)]
mod tests {
    use super::address_at;
    #[core::prelude::v1::test]
    fn hit_testing_respects_cell_edges_partial_rows_and_high_addresses() {
        for width in [4.8, 8., 22.5, 67.5] {
            assert_eq!(address_at(0x1003, 0x100d, width * 2., width), None);

            for column in 3..13 {
                assert_eq!(
                    address_at(0x1003, 0x100d, width * (column as f32 + 0.5), width),
                    Some(0x1000 + column)
                );
            }
            assert_eq!(address_at(0x1003, 0x100d, width * 13., width), None);
            assert_eq!(address_at(0x1000, 0x1010, width * 16., width), None);
            assert_eq!(
                address_at(u64::MAX - 15, u64::MAX, width * 14.5, width),
                Some(u64::MAX - 1)
            );
            assert_eq!(
                address_at(u64::MAX - 15, u64::MAX, width * 15., width),
                None
            );
        }
        assert_eq!(address_at(0, 16, -1., 8.), None);
        assert_eq!(address_at(0, 16, f32::NAN, 8.), None);
        assert_eq!(address_at(0, 16, 1., 0.), None);
    }
}
