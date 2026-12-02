//! Scrollbar minimap for the linear listing.
use crate::{panel_hub, program_panel::ProgramPanel};
use gpui_kit::{
    component::{
        ActiveTheme,
        menu::{ContextMenuExt, PopupMenuItem},
        tooltip::Tooltip,
    },
    *,
};
use kirin_application::minimap::{scroll_row, thumb};

impl ProgramPanel {
    fn minimap_scroll(&mut self, y: Pixels, grab: f32, cx: &mut Context<Self>) {
        let height = f32::from(self.minimap_bounds.size.height);
        let visible = height / self.linear_row_height();
        let (_, size) = thumb(height, self.view.listing.len(), visible, 0.);
        let row = scroll_row(
            f32::from(y - self.minimap_bounds.top()),
            grab,
            height,
            size,
            self.view.listing.len(),
            visible,
        );
        self.scroll
            .scroll_to_item_strict(row as usize, ScrollStrategy::Top);
        if let Some(row) = self.view.listing.row(row) {
            self.view.navigation.scroll_linear(row.address());
        }
        panel_hub::notify_session(cx);
        cx.notify();
    }

    pub(super) fn render_linear_minimap(
        &mut self,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let row_height = self.linear_row_height();
        let map = self.view.overview.clone();
        let scroll = self.scroll.clone();
        let selected = self.view.selected_address();
        if self
            .minimap_selection
            .is_none_or(|(address, _)| address != selected)
        {
            self.minimap_selection = self
                .view
                .listing
                .row_for_address(selected)
                .map(|row| (selected, row));
        }
        let selected_row = self.minimap_selection.map(|(_, row)| row);
        let function_color = cx
            .theme()
            .highlight_theme
            .style("function")
            .and_then(|style| style.color)
            .unwrap_or(cx.theme().primary);
        let code_color = cx.theme().foreground.opacity(0.12);
        let data_color = cx.theme().success;
        let thumb_color = cx.theme().foreground.opacity(0.06);
        let selected_color = function_color;
        let grip_color = cx.theme().foreground.opacity(0.7);
        let label_color = cx.theme().muted_foreground;
        let label_background = cx.theme().background.opacity(0.55);
        let label_font = font(cx.theme().mono_font_family.clone());
        let weak = cx.entity().downgrade();
        let menu_view = weak.clone();
        let drag_view = weak.clone();
        let dragging = self.minimap_drag.is_some();
        div()
            .id("linear-minimap")
            .w(px(64.))
            .absolute()
            .top_0()
            .right_0()
            .bottom_0()
            .occlude()
            .bg(cx.theme().background.opacity(0.78))
            .cursor_grab()
            .tooltip(|window, cx| {
                Tooltip::new("Overview of functions, code and data. Click or drag to scroll")
                    .build(window, cx)
            })
            .child(
                canvas(
                    move |bounds, _, cx| {
                        let _ = weak.update(cx, |panel, _| panel.minimap_bounds = bounds);
                    },
                    move |bounds, _, window, cx| {
                        // A drag follows the pointer anywhere in the window,
                        // as a scrollbar's does: the element's own handlers
                        // hear it only while it is over the minimap.
                        if dragging {
                            let view = drag_view.clone();
                            window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                                if phase != DispatchPhase::Bubble {
                                    return;
                                }
                                let _ = view.update(cx, |this, cx| {
                                    match (event.pressed_button, this.minimap_drag) {
                                        (Some(MouseButton::Left), Some(grab)) => {
                                            this.minimap_scroll(event.position.y, grab, cx)
                                        }
                                        // Released where no event reached us.
                                        _ => {
                                            this.minimap_drag = None;
                                            cx.notify();
                                        }
                                    }
                                });
                            });
                            let view = drag_view.clone();
                            window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                                if phase == DispatchPhase::Bubble
                                    && event.button == MouseButton::Left
                                {
                                    let _ = view.update(cx, |this, cx| {
                                        this.minimap_drag = None;
                                        cx.notify();
                                    });
                                }
                            });
                        }
                        // The overview spans the whole track; the thumb marks the rows on screen.
                        let height = f32::from(bounds.size.height);
                        // Merge subpixel bins before painting: no alpha stacking or dense striping.
                        let count = map.bins.len().min((height / 2.).ceil().max(1.) as usize);
                        let bin_height = height / count.max(1) as f32;
                        for index in 0..count {
                            let mut bin = kirin_application::minimap::Bin::default();
                            for source in &map.bins[index * map.bins.len() / count
                                ..(index + 1) * map.bins.len() / count]
                            {
                                bin.functions |= source.functions;
                                bin.code |= source.code;
                                bin.data |= source.data;
                            }
                            let y = index as f32 * bin_height;
                            for (present, x, width, color) in [
                                (bin.functions, 4., 4., function_color),
                                (bin.code, 10., 38., code_color),
                                (bin.data, 24., 32., data_color),
                            ] {
                                if present {
                                    window.paint_quad(fill(
                                        Bounds::new(
                                            bounds.origin + point(px(x), px(y)),
                                            size(px(width), px(bin_height.max(1.))),
                                        ),
                                        color,
                                    ));
                                }
                            }
                        }
                        // Prioritize substantial regions when neighboring labels collide.
                        for (y, name) in map.labels(height, height) {
                            let text: SharedString = if name.chars().count() > 8 {
                                format!(
                                    "{}…{}",
                                    name.chars().take(3).collect::<String>(),
                                    name.chars()
                                        .skip(name.chars().count() - 4)
                                        .collect::<String>()
                                )
                                .into()
                            } else {
                                name.to_owned().into()
                            };
                            let line = window.text_system().shape_line(
                                text.clone(),
                                px(10.),
                                &[TextRun {
                                    len: text.len(),
                                    font: label_font.clone(),
                                    color: label_color,
                                    background_color: None,
                                    underline: None,
                                    strikethrough: None,
                                }],
                                None,
                            );
                            let origin = bounds.origin + point(px(3.), px(y));
                            window.paint_quad(fill(
                                Bounds::new(
                                    bounds.origin + point(px(1.), px(y)),
                                    size(bounds.size.width - px(6.), px(14.)),
                                ),
                                label_background,
                            ));
                            let _ = line.paint(origin, px(14.), TextAlign::Left, None, window, cx);
                        }
                        let top = f32::from(-scroll.0.borrow().base_handle.offset().y) / row_height;
                        let (y, size_y) = thumb(height, map.rows, height / row_height, top);
                        window.paint_quad(fill(
                            Bounds::new(
                                bounds.origin + point(px(1.), px(y)),
                                size(bounds.size.width - px(2.), px(size_y)),
                            ),
                            thumb_color,
                        ));
                        window.paint_quad(fill(
                            Bounds::new(
                                bounds.origin + point(bounds.size.width - px(5.), px(y)),
                                size(px(4.), px(size_y)),
                            ),
                            grip_color,
                        ));
                        if let Some(row) = selected_row {
                            let y = (height * row as f32 / map.rows.max(1) as f32).min(height - 2.);
                            window.paint_quad(fill(
                                Bounds::new(
                                    bounds.origin + point(px(0.), px(y)),
                                    size(bounds.size.width, px(2.)),
                                ),
                                selected_color,
                            ));
                        }
                    },
                )
                .size_full(),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    let height = f32::from(this.minimap_bounds.size.height);
                    let top =
                        f32::from(-this.scroll.0.borrow().base_handle.offset().y) / row_height;
                    let (thumb_top, thumb_size) =
                        thumb(height, this.view.listing.len(), height / row_height, top);
                    let y = f32::from(event.position.y - this.minimap_bounds.top());
                    let grab = if y >= thumb_top && y <= thumb_top + thumb_size {
                        y - thumb_top
                    } else {
                        thumb_size / 2.
                    };
                    this.minimap_drag = Some(grab);
                    this.minimap_scroll(event.position.y, grab, cx);
                    cx.stop_propagation();
                }),
            )
            .on_scroll(cx.listener(move |this, event: &ScrollEvent, window, cx| {
                let offset = this.scroll.0.borrow().base_handle.offset();
                let delta = event.delta.pixel_delta(window.line_height());
                let row = ((f32::from(-offset.y - delta.y) / row_height).max(0.) as u64)
                    .min(this.view.listing.len().saturating_sub(1));
                this.scroll
                    .scroll_to_item_strict(row as usize, ScrollStrategy::Top);
                panel_hub::notify_session(cx);
                cx.notify();
                cx.stop_propagation();
            }))
            .context_menu(move |menu, _, _| {
                let view = menu_view.clone();
                menu.item(
                    PopupMenuItem::new("Scroll to selection").on_click(move |_, _, cx| {
                        let _ = view.update(cx, |panel, cx| {
                            if let Some(row) = panel
                                .view
                                .listing
                                .row_for_address(panel.view.selected_address())
                            {
                                panel
                                    .scroll
                                    .scroll_to_item(row as usize, ScrollStrategy::Nearest);
                                cx.notify();
                            }
                        });
                    }),
                )
                .separator()
                .item(
                    PopupMenuItem::new("Hide minimap")
                        .on_click(|_, _, cx| crate::preferences_ui::set_minimap_visible(false, cx)),
                )
            })
    }
}
