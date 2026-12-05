//! Draws the fields of a structure or union to scale, similar to the memory map.
//!
//! Fields are painted spans, undefined bytes stay blank and the selected field is outlined.
//! The line below the bar names what the pointer is over.

use super::*;

impl TypesWindow {
    // Returns the layout bar, or `None` for types without fields. The bar is painted in a
    // single canvas, so nothing overflows its square corners.
    pub(super) fn layout_bar(
        &self,
        table: &TypeTable,
        def: &TypeDef,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let (TypeKind::Struct {
            size: length,
            fields,
        }
        | TypeKind::Union {
            size: length,
            fields,
        }) = &def.kind
        else {
            return None;
        };
        let theme = cx.theme().clone();
        let layout = self.layout();
        let total = (*length).max(1);

        // Keep exact byte spans and scale them only once the numbers are final.
        let spans: Vec<(u64, u64)> = fields
            .iter()
            .map(|f| {
                let length = table.size_of(&f.ty, layout).unwrap_or(1).max(1);
                (
                    f.offset.min(total),
                    f.offset.saturating_add(length).min(total),
                )
            })
            .collect();
        let fraction = move |offset: u64| offset as f32 / total as f32;
        let colors: Vec<Hsla> = (0..fields.len())
            .map(|i| theme.info.opacity(if i % 2 == 0 { 0.45 } else { 0.65 }))
            .collect();
        let selected: Vec<(u64, u64)> = self
            .selection()
            .iter()
            .filter_map(|i| spans.get(*i).copied())
            .collect();
        let shown = self.bar_hover.or(self.item());
        let detail = shown
            .and_then(|i| Some((fields.get(i)?, spans.get(i)?)))
            .map(|(field, (start, end))| {
                format!(
                    "{}  ·  {}  ·  0x{start:x}–0x{end:x}",
                    if field.name.is_empty() {
                        "(unnamed)"
                    } else {
                        &field.name
                    },
                    table.declare(&field.ty, "", Spelling::Short),
                )
            })
            .filter(|_| self.bar_hover.is_some() || selected.len() < 2)
            .unwrap_or_else(|| {
                match (
                    selected.iter().map(|s| s.0).min(),
                    selected.iter().map(|s| s.1).max(),
                ) {
                    (Some(start), Some(end)) if selected.len() > 1 => {
                        format!(
                            "{} fields selected  ·  0x{start:x}–0x{end:x}",
                            selected.len()
                        )
                    }
                    _ => "Hover over the bar to identify a field".into(),
                }
            });
        let undefined: u64 = total.saturating_sub(covered(&spans));
        let summary = if undefined == 0 {
            format!("0x{total:x} bytes")
        } else {
            format!("0x{total:x} bytes, 0x{undefined:x} undefined")
        };
        let paint_spans = spans.clone();
        let hit_spans = spans.clone();
        let click_spans = spans;
        let weak = cx.entity().downgrade();
        let outline = theme.foreground;
        let boundary = theme.background;
        let hit = move |spans: &[(u64, u64)], x: f32| -> Option<usize> {
            let at = (x.clamp(0., 1.) * total as f32) as u64;

            // Pick the narrowest span under the pointer, so a small union member stays reachable
            // under a wide one.
            spans
                .iter()
                .enumerate()
                .filter(|(_, (start, end))| *start <= at && at < (*end).max(start + 1))
                .min_by_key(|(_, (start, end))| end - start)
                .map(|(i, _)| i)
        };
        Some(
            div()
                .flex_shrink_0()
                .px_3()
                .pt_2()
                .pb_1p5()
                .child(
                    div()
                        .id("type-layout-bar")
                        .relative()
                        .w_full()
                        .h(px(20.))
                        .bg(theme.muted.opacity(0.35))
                        .cursor_pointer()
                        .child(
                            canvas(
                                move |bounds, _, cx| {
                                    let _ = weak.update(cx, |this, _| this.bar_bounds = bounds);
                                },
                                move |bounds, _, window, _| {
                                    let width = f32::from(bounds.size.width);
                                    let height = bounds.size.height;
                                    let quad =
                                        |x: f32, w: f32, color: Hsla, window: &mut Window| {
                                            window.paint_quad(fill(
                                                Bounds::new(
                                                    bounds.origin + point(px(x), px(0.)),
                                                    size(px(w), height),
                                                ),
                                                color,
                                            ));
                                        };
                                    for ((start, end), color) in paint_spans.iter().zip(&colors) {
                                        let left = (width * fraction(*start)).floor();
                                        let right = (width * fraction(*end)).ceil().max(left + 1.);
                                        quad(left, right - left, *color, window);

                                        if left > 0. {
                                            quad(left, 1., boundary, window);
                                        }
                                    }
                                    for &(start, end) in &selected {
                                        let left = (width * fraction(start))
                                            .floor()
                                            .min((width - 2.).max(0.));
                                        let right = (width * fraction(end))
                                            .ceil()
                                            .max(left + 2.)
                                            .min(width);
                                        let h = f32::from(height);

                                        for (x, y, w, hh) in [
                                            (left, 0., right - left, 2.),
                                            (left, h - 2., right - left, 2.),
                                            (left, 0., 2., h),
                                            (right - 2., 0., 2., h),
                                        ] {
                                            window.paint_quad(fill(
                                                Bounds::new(
                                                    bounds.origin + point(px(x), px(y)),
                                                    size(px(w), px(hh)),
                                                ),
                                                outline,
                                            ));
                                        }
                                    }
                                },
                            )
                            .size_full(),
                        )
                        .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                            let width = f32::from(this.bar_bounds.size.width).max(1.);
                            let x = f32::from(event.position.x - this.bar_bounds.left()) / width;
                            let found = hit(&hit_spans, x);

                            if this.bar_hover != found {
                                this.bar_hover = found;
                                cx.notify();
                            }
                        }))
                        .on_hover(cx.listener(|this, hovered, _, cx| {
                            if !hovered && this.bar_hover.take().is_some() {
                                cx.notify();
                            }
                        }))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                                let width = f32::from(this.bar_bounds.size.width).max(1.);
                                let x =
                                    f32::from(event.position.x - this.bar_bounds.left()) / width;
                                if let Some(index) = hit(&click_spans, x) {
                                    this.select_cell(grid::Key::Item(index), None, window, cx);
                                }
                            }),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .gap_3()
                        .mt_1()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(div().flex_1().min_w_0().text_ellipsis().child(detail))
                        .child(
                            div()
                                .flex_shrink_0()
                                .font_family(cx.theme().mono_font_family.clone())
                                .child(summary),
                        ),
                ),
        )
    }
}

// Returns the number of bytes covered by at least one span.
fn covered(spans: &[(u64, u64)]) -> u64 {
    let mut sorted: Vec<_> = spans.to_vec();
    sorted.sort();
    let (mut total, mut reach) = (0u64, 0u64);

    for (start, end) in sorted {
        let start = start.max(reach);
        if end > start {
            total += end - start;
            reach = end;
        }
    }
    total
}
