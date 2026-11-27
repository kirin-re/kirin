//! Permission-colored map for the manager's selected address space.
use super::Manager;
use gpui_kit::{
    component::{ActiveTheme, tooltip::Tooltip},
    *,
};
use kirin_application::memory_layout::{Backing, Block};
fn color(block: &Block, cx: &App) -> Hsla {
    if matches!(block.backing, Backing::Unavailable) {
        cx.theme().muted_foreground.opacity(0.28)
    } else if block.executable {
        cx.theme().success.opacity(0.65)
    } else if block.writable {
        cx.theme().warning.opacity(0.65)
    } else if block.readable {
        cx.theme().primary.opacity(0.65)
    } else {
        cx.theme().muted_foreground.opacity(0.5)
    }
}
impl Manager {
    pub(super) fn render_map(&self, cx: &mut Context<Self>) -> AnyElement {
        let space_name = self
            .selected
            .and_then(|i| self.layout.blocks.get(i))
            .map_or(&self.primary, |b| &b.space)
            .clone();
        let Some(space) = self.overview.spaces.get(&space_name).cloned() else {
            return div().into_any_element();
        };
        let colors: Vec<_> = space
            .bins
            .iter()
            .map(|i| i.map(|i| color(&self.layout.blocks[i], cx)))
            .collect();
        let selected = self
            .selected
            .and_then(|i| self.layout.blocks.get(i))
            .filter(|b| b.space == space_name)
            .map(|b| {
                (
                    space.fraction(b.start),
                    space.fraction(b.end().unwrap_or(b.start)),
                )
            });
        let detail = self
            .map_hover
            .or(self.selected)
            .and_then(|i| self.layout.blocks.get(i).map(|b| (i, b)))
            .filter(|(_, b)| b.space == space_name)
            .map(|(i, b)| {
                format!(
                    "{} · 0x{:x}–0x{:x}",
                    self.overview.labels[i],
                    b.start,
                    b.end().unwrap_or(b.start)
                )
            })
            .unwrap_or_else(|| "Select a block to inspect it".into());
        let range = format!("0x{:x}–0x{:x}", space.start, space.end);
        let paint_space = space.clone();
        let hover_space = space.clone();
        let weak = cx.entity().downgrade();
        let selection_color = cx.theme().foreground;
        let boundary = cx.theme().background;
        let selection_locked = self.busy || self.editor.is_some();
        div()
            .flex_shrink_0()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .mb_1()
                    .text_xs()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_ellipsis()
                            .child(format!("Memory · {space_name}")),
                    )
                    .children(
                        [
                            ("Executable", cx.theme().success),
                            ("Writable", cx.theme().warning),
                            ("Read-only", cx.theme().primary),
                            ("Unavailable", cx.theme().muted_foreground.opacity(0.43)),
                        ]
                        .map(|(label, color)| {
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(
                                    div()
                                        .w(px(6.))
                                        .h(px(6.))
                                        .rounded_sm()
                                        .bg(color.opacity(0.65)),
                                )
                                .child(div().text_color(cx.theme().muted_foreground).child(label))
                        }),
                    ),
            )
            .child(
                div()
                    .id("memory-map")
                    .relative()
                    .w_full()
                    .h(px(28.))
                    .bg(cx.theme().muted.opacity(0.35))
                    .tooltip(move |window, cx| {
                        Tooltip::new(if selection_locked {
                            "Finish editing before selecting another block."
                        } else {
                            "Click to select a block. Gaps are unmapped."
                        })
                        .build(window, cx)
                    })
                    .child(
                        canvas(
                            move |bounds, _, cx| {
                                let _ = weak.update(cx, |this, _| this.map_bounds = bounds);
                            },
                            move |bounds, _, window, _| {
                                let width = f32::from(bounds.size.width);
                                let step = width / colors.len().max(1) as f32;
                                let mut i = 0;
                                while i < colors.len() {
                                    let start = i;
                                    let id = paint_space.bins[i];
                                    while i < colors.len() && paint_space.bins[i] == id {
                                        i += 1;
                                    }
                                    if let Some(color) = colors[start] {
                                        let x = step * start as f32;
                                        window.paint_quad(fill(
                                            Bounds::new(
                                                bounds.origin + point(px(x), px(0.)),
                                                size(
                                                    px(step * (i - start) as f32),
                                                    bounds.size.height,
                                                ),
                                            ),
                                            color,
                                        ));
                                        if x > 0. {
                                            window.paint_quad(fill(
                                                Bounds::new(
                                                    bounds.origin + point(px(x), px(0.)),
                                                    size(px(1.), bounds.size.height),
                                                ),
                                                boundary,
                                            ));
                                        }
                                    }
                                }
                                if let Some((start, end)) = selected {
                                    let left = (width * start).min((width - 2.).max(0.));
                                    let right = (width * end).max(left + 2.).min(width);
                                    let height = f32::from(bounds.size.height);
                                    for (x, y, w, h) in [
                                        (left, 0., right - left, 2.),
                                        (left, height - 2., right - left, 2.),
                                        (left, 0., 2., height),
                                        (right - 2., 0., 2., height),
                                    ] {
                                        window.paint_quad(fill(
                                            Bounds::new(
                                                bounds.origin + point(px(x), px(y)),
                                                size(px(w), px(h)),
                                            ),
                                            selection_color,
                                        ));
                                    }
                                }
                            },
                        )
                        .size_full(),
                    )
                    .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                        let width = f32::from(this.map_bounds.size.width);
                        let hit = hover_space.hit(
                            f32::from(event.position.x - this.map_bounds.left()) as f64
                                / width as f64,
                        );
                        if this.map_hover != hit {
                            this.map_hover = hit;
                            cx.notify();
                        }
                    }))
                    .on_hover(cx.listener(|this, hovered, _, cx| {
                        if !hovered && this.map_hover.take().is_some() {
                            cx.notify();
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                            if this.busy || this.editor.is_some() {
                                return;
                            }
                            let width = f32::from(this.map_bounds.size.width);
                            if let Some(index) = space.hit(
                                f32::from(event.position.x - this.map_bounds.left()) as f64
                                    / width as f64,
                            ) {
                                this.selected = Some(index);
                                this.reveal_selection = true;
                                this.error = None;
                                cx.notify();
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
                    .text_color(cx.theme().muted_foreground)
                    .child(div().flex_1().min_w_0().text_ellipsis().child(detail))
                    .child(div().font_family("Noto Sans Mono").child(range)),
            )
            .into_any_element()
    }
}
