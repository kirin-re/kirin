//! Virtualized raw memory inspection, independent of instruction/data boundaries.
mod menu;
use crate::program_panel::ProgramPanel;
use gpui_kit::{
    component::{
        ActiveTheme, Disableable, Sizable,
        button::{Button, ButtonVariants},
        input::{Input, InputEvent, InputState},
        menu::ContextMenuExt,
        scroll::ScrollableElement,
    },
    prelude::FluentBuilder,
    *,
};
use kirin_application::{
    bytes::{ByteSelection, CopyFormat, CursorJump},
    context::ProgramContext,
};

actions!(bytes, [CopyHex, FocusAddress]);
#[derive(Action, Clone, PartialEq, serde::Deserialize)]
#[action(namespace = bytes, no_json)]
struct MoveCursor {
    delta: i64,
    rows: bool,
    extend: bool,
}

#[derive(Action, Clone, PartialEq, serde::Deserialize)]
#[action(namespace = bytes, no_json)]
struct JumpCursor {
    jump: CursorJump,
    extend: bool,
}

pub fn init(cx: &mut App) {
    cx.bind_keys([KeyBinding::new(
        "ctrl-l",
        FocusAddress,
        Some("ByteInspector"),
    )]);
    cx.bind_keys([KeyBinding::new(
        "ctrl-c",
        CopyHex,
        Some("ByteInspector && !ByteControls"),
    )]);
    for (key, shift_key, jump) in [
        ("home", "shift-home", CursorJump::RowStart),
        ("end", "shift-end", CursorJump::RowEnd),
        ("ctrl-home", "shift-ctrl-home", CursorJump::RegionStart),
        ("ctrl-end", "shift-ctrl-end", CursorJump::RegionEnd),
        ("pageup", "shift-pageup", CursorJump::PageUp),
        ("pagedown", "shift-pagedown", CursorJump::PageDown),
    ] {
        for extend in [false, true] {
            let key = if extend { shift_key } else { key };
            cx.bind_keys([KeyBinding::new(
                key,
                JumpCursor { jump, extend },
                Some("ByteInspector && !ByteControls"),
            )]);
        }
    }
    for (key, delta, rows, extend) in [
        ("left", -1, false, false),
        ("right", 1, false, false),
        ("up", -1, true, false),
        ("down", 1, true, false),
        ("shift-left", -1, false, true),
        ("shift-right", 1, false, true),
        ("shift-up", -1, true, true),
        ("shift-down", 1, true, true),
    ] {
        cx.bind_keys([KeyBinding::new(
            key,
            MoveCursor {
                delta,
                rows,
                extend,
            },
            Some("ByteInspector && !ByteControls"),
        )]);
    }
}

struct Inspector {
    view: WeakEntity<ProgramPanel>,
    context: ProgramContext,
    region: kirin_domain::program::Region,
    scroll: UniformListScrollHandle,
    columns: u64,
    selection: ByteSelection,
    dragging: bool,
    drag_task: Option<Task<()>>,
    grid_bounds: Bounds<Pixels>,
    menu_target: Option<(u64, Point<Pixels>)>,
    focus: FocusHandle,
    address_field: Entity<InputState>,
    status: String,
    copying: bool,
}
pub fn open(
    view: WeakEntity<ProgramPanel>,
    context: ProgramContext,
    window: &mut Window,
    cx: &mut App,
) {
    let address = context.address();
    let Some(region) = context
        .program
        .regions
        .iter()
        .find(|region| region.contains(address))
        .cloned()
    else {
        return;
    };
    let title = format!("Bytes: {} ({})", region.name, context.program.address_space);
    let key = format!(
        "bytes:{}:{}:{}",
        context.program.image, context.program.address_space, region.name
    );
    crate::dialog_window::open(
        key,
        title,
        size(px(760.), px(560.)),
        window,
        cx,
        move |window, cx| {
            let address_field = cx.new(|cx| {
                InputState::new(window, cx).placeholder("Hex address or symbol (Ctrl+L)")
            });
            let inspector = cx.new(|cx| {
                cx.subscribe_in(
                    &address_field,
                    window,
                    |this: &mut Inspector, _, event: &InputEvent, window, cx| {
                        if matches!(event, InputEvent::PressEnter { .. }) {
                            this.jump(window, cx);
                        }
                    },
                )
                .detach();
                Inspector {
                    view,
                    context,
                    region,
                    scroll: UniformListScrollHandle::new(),
                    columns: 0,
                    selection: ByteSelection::new(address),
                    dragging: false,
                    drag_task: None,
                    grid_bounds: Bounds::default(),
                    menu_target: None,
                    focus: cx.focus_handle(),
                    address_field,
                    status: String::new(),
                    copying: false,
                }
            });
            window.focus(&inspector.read(cx).focus.clone(), cx);
            crate::dialog_window::Content::new(inspector)
        },
    );
}
impl Inspector {
    fn source_matches(&self, cx: &App) -> bool {
        self.view.upgrade().is_some_and(|view| {
            let panel = view.read(cx);
            let program = &panel.view.program;
            crate::panel_hub::hub(cx)
                .read(cx)
                .views
                .contains_key(&panel.id)
                && program.image == self.context.program.image
                && program.address_space == self.context.program.address_space
        })
    }

    fn begin_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dragging = true;
        self.drag_task = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(50))
                    .await;
                let running = this.update_in(cx, |this, window, cx| {
                    if !this.dragging || !this.focus.is_focused(window) {
                        this.dragging = false;
                        return false;
                    }
                    let bounds = this.grid_bounds;
                    if bounds.size.height <= px(0.) {
                        return true;
                    }
                    let y = window.mouse_position().y;
                    let direction = if y < bounds.top() + px(24.) {
                        -1
                    } else if y > bounds.bottom() - px(24.) {
                        1
                    } else {
                        return true;
                    };
                    let outside = if direction < 0 {
                        bounds.top() - y
                    } else {
                        y - bounds.bottom()
                    };
                    let step = 1 + (f32::from(outside).max(0.) / 24.).min(3.) as u64;
                    let columns = this.columns.max(1);
                    let top = (f32::from(-this.scroll.0.borrow().base_handle.offset().y) / 24.)
                        .floor()
                        .max(0.) as u64;
                    let visible = (f32::from(bounds.size.height) / 24.).floor().max(1.) as u64;
                    let rows = this.region.length.div_ceil(columns);
                    let next_top = if direction < 0 {
                        top.saturating_sub(step)
                    } else {
                        top.saturating_add(step).min(rows.saturating_sub(visible))
                    };
                    let row = if direction < 0 {
                        next_top
                    } else {
                        next_top.saturating_add(visible - 1).min(rows - 1)
                    };
                    let column = (this.selection.cursor - this.region.start) % columns;
                    let offset = row
                        .saturating_mul(columns)
                        .saturating_add(column)
                        .min(this.region.length - 1);
                    let address = this.region.start + offset;
                    if next_top != top || address != this.selection.cursor {
                        this.scroll
                            .scroll_to_item_strict(next_top as usize, ScrollStrategy::Top);
                        this.select(address, true, cx);
                    }
                    true
                });
                if !matches!(running, Ok(true)) {
                    break;
                }
            }
        }));
    }

    fn end_drag(&mut self) {
        self.dragging = false;
        self.drag_task = None;
    }

    fn jump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let knowledge = crate::knowledge_ui::snapshot(&self.context.program.image, cx);
        match kirin_application::goto::resolve(
            &self.context.program,
            knowledge.as_deref(),
            self.selection.cursor,
            self.address_field.read(cx).value().as_ref(),
        ) {
            Ok(address) => {
                if let Some(region) = self
                    .context
                    .program
                    .regions
                    .iter()
                    .find(|region| region.contains(address))
                    .cloned()
                {
                    self.region = region;
                    self.columns = 0;
                    self.select(address, false, cx);
                    window.focus(&self.focus, cx);
                }
            }
            Err(error) => self.status = error,
        }
        cx.notify();
    }
    fn select(&mut self, address: u64, extend: bool, cx: &mut Context<Self>) {
        self.selection.select(address, extend);
        self.status.clear();
        cx.notify();
    }
    fn copy(&mut self, format: CopyFormat, window: &mut Window, cx: &mut Context<Self>) {
        if self.copying {
            return;
        }
        let (start, end) = self.selection.bounds();
        // Keep bounded menu copies in the input callback; large copies use a worker.
        if end.saturating_sub(start) < 65536 {
            let result =
                kirin_application::bytes::copy(&self.context.program, self.selection, format);
            self.finish_copy(result, format, cx);
            return;
        }
        self.copying = true;
        self.status = "Copying…".into();
        let program = self.context.program.clone();
        let selection = self.selection;
        let work = cx
            .background_executor()
            .spawn(async move { kirin_application::bytes::copy(&program, selection, format) });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| this.finish_copy(result, format, cx));
        })
        .detach();
        cx.notify();
    }
    fn finish_copy(
        &mut self,
        result: Result<String, String>,
        format: CopyFormat,
        cx: &mut Context<Self>,
    ) {
        self.copying = false;
        match result {
            Ok(text) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                self.status = format!("Copied {}", format.label());
            }
            Err(error) => self.status = error,
        }
        cx.notify();
    }
}
impl Render for Inspector {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let available = f32::from(window.viewport_size().width);
        let address_digits = if self.region.end().unwrap_or(self.region.start) > u32::MAX as u64 {
            16
        } else {
            8
        };
        let columns = if available < 460. {
            if address_digits == 16 { 2u64 } else { 4 }
        } else if available < 760. {
            8
        } else {
            16
        };
        let count = self.region.length.div_ceil(columns) as usize;
        if self.columns != columns {
            self.columns = columns;
            self.scroll.scroll_to_item(
                ((self.selection.cursor - self.region.start) / columns) as usize,
                ScrollStrategy::Top,
            );
        }
        let height = (f32::from(window.viewport_size().height) - 340.)
            .clamp(48., 480.)
            .min(count as f32 * 24.);
        let program = self.context.program.clone();
        let region = self.region.clone();
        let selection = self.selection;
        let weak = cx.entity().downgrade();
        let bounds_view = weak.clone();
        let release_view = weak.clone();
        let menu_view = weak.clone();
        let (start, end) = selection.bounds();
        div()
            .key_context("ByteInspector")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .gap_2()
            .on_action(cx.listener(|this, _: &CopyHex, window, cx| this.copy(CopyFormat::Hex, window, cx)))
            .on_action(cx.listener(|this, _: &FocusAddress, window, cx| {
                this.address_field.update(cx, |field, cx| field.focus(window, cx));
            }))
            .on_action(cx.listener(|this, action: &MoveCursor, window, cx| {
                // Live Shift: a held key repeats its original keystroke.
                let extend = window.modifiers().shift;
                let delta = action.delta * if action.rows { this.columns as i64 } else { 1 };
                this.selection.move_by(delta, extend, &this.region);
                this.status.clear();
                this.scroll.scroll_to_item(((this.selection.cursor - this.region.start) / this.columns) as usize, ScrollStrategy::Nearest);
                cx.notify();
            }))
            .on_action(cx.listener(move |this, action: &JumpCursor, _, cx| {
                let columns = this.columns.max(1);
                let previous_row = (this.selection.cursor - this.region.start) / columns;
                this.selection.jump(action.jump, columns, (height / 24.).floor() as u64, action.extend, &this.region);
                this.status.clear();
                let row = (this.selection.cursor - this.region.start) / columns;
                if matches!(action.jump, CursorJump::PageUp | CursorJump::PageDown) {
                    let top = (f32::from(-this.scroll.0.borrow().base_handle.offset().y) / 24.).floor().max(0.) as u64;
                    let top = if row >= previous_row { top.saturating_add(row - previous_row) } else { top.saturating_sub(previous_row - row) };
                    this.scroll.scroll_to_item_strict(top as usize, ScrollStrategy::Top);
                } else {
                    this.scroll.scroll_to_item(row as usize, ScrollStrategy::Nearest);
                }
                cx.notify();
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.end_drag()),
            )
            .child(div().key_context("ByteControls").flex().items_center().gap_2()
                .child(div().flex_1().min_w_0().child(Input::new(&self.address_field).small()))
                .child(Button::new("inspect-address").small().label("Go")
                    .on_click(cx.listener(|this, _, window, cx| this.jump(window, cx)))))
            .child(div().text_xs().child(
                "Arrows / Page Up / Page Down move; Home / End jump within a row, Ctrl to region ends. Shift extends. ?? unavailable; . nonprinting.",
            ))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .font_family("Noto Sans Mono")
                            .text_xs()
                            .child(format!("0x{start:x}–0x{end:x} · {} {}", end - start + 1, if start == end { "byte" } else { "bytes" })),
                    )
                    .child(
                        Button::new("copy-hex")
                            .xsmall()
                            .ghost()
                            .label("Copy hex")
                            .disabled(self.copying)
                            .on_click(cx.listener(|this, _, window, cx| this.copy(CopyFormat::Hex, window, cx))),
                    )
                    .child(Button::new("copy-utf8").xsmall().ghost().label("Copy UTF-8")
                        .disabled(self.copying).on_click(cx.listener(|this, _, window, cx| this.copy(CopyFormat::Utf8, window, cx))))
                    .child(
                        Button::new("go-to-byte")
                            .xsmall()
                            .ghost()
                            .label("Go to selection")
                            .disabled(!self.source_matches(cx))
                            // The inspector stays open beside the listing.
                            .on_click(cx.listener(|this, _, _, cx| {
                                let address = this.selection.cursor;
                                let _ = this
                                    .view
                                    .update(cx, |panel, cx| panel.navigate(address, cx));
                            })),
                    ),
            )
            .when(!self.status.is_empty(), |body| {
                // Writes are progress ("Copying…"), confirmations ("Copied …") or errors.
                let tone = if self.status.ends_with('…') {
                    crate::alerts::Tone::Progress
                } else if self.status.starts_with("Copied") {
                    crate::alerts::Tone::Info
                } else {
                    crate::alerts::Tone::Error
                };
                body.child(crate::alerts::strip(
                    tone,
                    None,
                    self.status.clone(),
                    crate::alerts::Density::Compact,
                    cx,
                ))
            })
            .child(div().id("byte-grid-menu").child(
                div()
                    .id("raw-byte-scroll")
                    .relative()
                    .h(px(height))
                    .pr_3()
                    .child(canvas(
                        move |bounds, _, cx| {
                            let _ = bounds_view.update(cx, |this, _| this.grid_bounds = bounds);
                        },
                        move |_, _, window, _| {
                            window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                                if phase.capture() && event.button == MouseButton::Left {
                                    let _ = release_view.update(cx, |this, _| this.end_drag());
                                }
                            });
                        },
                    ).absolute().size_full())
                    .child(
                        uniform_list("raw-byte-rows", count, move |range, _, cx| {
                            range
                                .map(|index| {
                                    let start = region.start + index as u64 * columns;
                                    let length =
                                        (region.length - index as u64 * columns).min(columns);
                                    let mut ascii = div().flex().flex_shrink_0();
                                    let mut hex = div()
                                        .flex()
                                        .gap(px(5.))
                                        .w(px(columns as f32 * 23.))
                                        .flex_shrink_0();
                                    for offset in 0..length {
                                        let address = start + offset;
                                        let text = program
                                            .byte_at(address)
                                            .map(|byte| format!("{byte:02x}"))
                                            .unwrap_or_else(|| "??".into());
                                        let byte = program.byte_at(address);
                                        let character = byte.map(|byte| if byte.is_ascii_graphic() || byte == b' ' { byte as char } else { '.' }).unwrap_or('?');
                                        hex = hex.child(byte_cell("byte", address, text, 18., &weak, selection, cx));
                                        ascii = ascii.child(byte_cell("ascii", address, character.to_string(), 8., &weak, selection, cx));
                                    }
                                    div()
                                        .id(index)
                                        .h(px(24.))
                                        .flex()
                                        .items_center()
                                        .gap_3()
                                        .font_family("Noto Sans Mono")
                                        .text_xs()
                                        .child(
                                            div()
                                                .w(px(address_digits as f32 * 8. + 4.))
                                                .flex_shrink_0()
                                                .text_color(cx.theme().muted_foreground)
                                                .child(format!("{start:0address_digits$x}")),
                                        )
                                        .child(hex)
                                        .child(ascii)
                                })
                                .collect::<Vec<_>>()
                        })
                        .track_scroll(&self.scroll)
                        .size_full(),
                    )
                    .vertical_scrollbar(&self.scroll),
            ).context_menu(move |menu, window, cx| {
                let Ok(address) = menu_view.update(cx, |this, _| {
                    this.menu_target.filter(|(_, point)| *point == window.mouse_position()).map_or(this.selection.cursor, |(address, _)| address)
                }) else { return menu; };
                menu::build(&menu_view, address, menu, window, cx)
            }))
    }
}

fn byte_cell(
    column: &'static str,
    address: u64,
    text: String,
    width: f32,
    view: &WeakEntity<Inspector>,
    selection: ByteSelection,
    cx: &App,
) -> impl IntoElement {
    let press = view.clone();
    let drag = view.clone();
    let menu_view = view.clone();
    div()
        .id((column, address))
        .w(px(width))
        .font_family(cx.theme().font_family.clone())
        .cursor_crosshair()
        .when(selection.contains(address), |byte| {
            byte.bg(cx.theme().selection)
        })
        .child(div().font_family("Noto Sans Mono").child(text))
        .on_mouse_down(MouseButton::Left, move |event, window, cx| {
            let _ = press.update(cx, |this, cx| {
                window.focus(&this.focus, cx);
                this.begin_drag(window, cx);
                this.select(address, event.modifiers.shift, cx);
            });
            cx.stop_propagation();
        })
        .on_mouse_move(move |event, _, cx| {
            if event.pressed_button == Some(MouseButton::Left) {
                let _ = drag.update(cx, |this, cx| {
                    if this.dragging && this.selection.cursor != address {
                        this.select(address, true, cx);
                    }
                });
            }
        })
        .on_mouse_down(MouseButton::Right, move |event, _, cx| {
            let _ = menu_view.update(cx, |this, _| {
                this.menu_target = Some((address, event.position))
            });
        })
}
