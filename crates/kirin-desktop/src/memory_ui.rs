//! Image-bound memory manager. Project edits compose over immutable loader facts.
#[path = "memory_map.rs"]
mod map;
use crate::{knowledge_ui, panel_hub, program_panel::ProgramPanel};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    component::{
        ActiveTheme, Disableable, IconName, Selectable, Sizable, TitleBar,
        button::{Button, ButtonVariants},
        input::{Input, InputState},
    },
    *,
};
use kirin_application::{
    context::ProgramContext,
    memory_layout::{Backing, Block, Layout},
};
use std::{collections::BTreeMap, path::PathBuf, sync::Arc};
actions!(memory, [CloseMemory]);
#[derive(Default)]
struct Windows(BTreeMap<String, AnyWindowHandle>);
impl Global for Windows {}
pub fn init(cx: &mut App) {
    cx.set_global(Windows::default());
    cx.bind_keys([KeyBinding::new("escape", CloseMemory, Some("MemoryWindow"))]);
}
pub fn open(
    context: ProgramContext,
    source: Option<PathBuf>,
    source_view: WeakEntity<ProgramPanel>,
    cx: &mut App,
) {
    let image = context.program.image.clone();
    if let Some(handle) = cx.global::<Windows>().0.get(&image)
        && handle
            .update(cx, |_, window, _| window.activate_window())
            .is_ok()
    {
        return;
    }
    let title = format!("Memory blocks · {}", context.program.name);
    let result = gpui_kit::open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(980.), px(620.)),
                cx,
            ))),
            window_min_size: Some(size(px(640.), px(420.))),
            kind: WindowKind::Floating,
            focus: true,
            is_minimizable: false,
            titlebar: None,
            window_decorations: Some(WindowDecorations::Client),
            window_background: WindowBackgroundAppearance::Transparent,
            ..TitleBar::window_options()
        },
        cx,
        |window, cx| {
            window.set_window_title(&title);
            cx.new(|cx| {
                let focus = cx.focus_handle();
                window.focus(&focus, cx);
                let layout = knowledge_ui::snapshot(&image, cx)
                    .and_then(|d| d.memory_layout(&context.program).ok().flatten())
                    .unwrap_or_else(|| Layout::from_program(&context.program));
                let selected = layout.blocks.iter().position(|b| {
                    b.space == context.program.address_space
                        && b.start <= context.address()
                        && b.end().is_some_and(|end| context.address() < end)
                });
                cx.observe(&panel_hub::hub(cx), |this: &mut Manager, _, cx| {
                    this.refresh(cx);
                    cx.notify();
                })
                .detach();
                Manager {
                    title,
                    image: image.clone(),
                    primary: context.program.address_space.clone(),
                    source,
                    source_view,
                    context,
                    overview: kirin_application::memory_overview::Overview::new(&layout),
                    map_bounds: Bounds::default(),
                    last_viewport: Size::default(),
                    map_hover: None,
                    layout: Arc::new(layout),
                    scroll: UniformListScrollHandle::new(),
                    reveal_selection: true,
                    selected,
                    focus,
                    editor: None,
                    busy: false,
                    error: None,
                    revision: knowledge_ui::snapshot(&image, cx).map_or(0, |d| d.revision()),
                }
            })
        },
    );
    match result {
        Ok((handle, _)) => {
            cx.global_mut::<Windows>().0.insert(image, handle);
        }
        Err(error) => eprintln!("Could not open memory manager: {error}"),
    }
}
struct Editor {
    index: Option<usize>,
    split: bool,
    fields: Vec<Entity<InputState>>,
    flags: [bool; 3],
    mode: u8,
}
struct Manager {
    title: String,
    image: String,
    primary: String,
    source: Option<PathBuf>,
    source_view: WeakEntity<ProgramPanel>,
    context: ProgramContext,
    layout: Arc<Layout>,
    overview: kirin_application::memory_overview::Overview,
    map_bounds: Bounds<Pixels>,
    last_viewport: Size<Pixels>,
    map_hover: Option<usize>,
    scroll: UniformListScrollHandle,
    reveal_selection: bool,
    selected: Option<usize>,
    focus: FocusHandle,
    editor: Option<Editor>,
    busy: bool,
    error: Option<String>,
    revision: u64,
}
impl Manager {
    fn source_open(&self, cx: &App) -> bool {
        panel_hub::hub(cx)
            .read(cx)
            .contexts
            .values()
            .any(|context| context.program.image == self.image)
    }
    fn refresh(&mut self, cx: &App) {
        if self.busy || self.editor.is_some() {
            return;
        }
        if let Some(document) = knowledge_ui::snapshot(&self.image, cx)
            && document.revision() != self.revision
        {
            let baseline = panel_hub::hub(cx)
                .read(cx)
                .expanded
                .get(&self.image)
                .map(|entry| entry.0.program.clone());
            if let Some(baseline) = baseline {
                match document.memory_layout(&baseline) {
                    Ok(layout) => {
                        let selected = self
                            .selected
                            .and_then(|i| self.layout.blocks.get(i))
                            .map(|b| (b.space.clone(), b.start));
                        self.layout =
                            Arc::new(layout.unwrap_or_else(|| Layout::from_program(&baseline)));
                        self.overview =
                            kirin_application::memory_overview::Overview::new(&self.layout);
                        self.map_hover = None;
                        self.selected = selected.and_then(|(space, start)| {
                            self.layout
                                .blocks
                                .iter()
                                .position(|b| b.space == space && b.start == start)
                        });
                        self.revision = document.revision();
                        self.selected = self.selected.filter(|i| *i < self.layout.blocks.len());
                    }
                    Err(error) => self.error = Some(error),
                }
            }
        }
    }
    fn edit(
        &mut self,
        index: Option<usize>,
        split: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let block = index
            .and_then(|i| self.layout.blocks.get(i))
            .cloned()
            .unwrap_or_else(|| Block {
                name: "New block".into(),
                space: self.primary.clone(),
                start: self
                    .layout
                    .blocks
                    .iter()
                    .filter(|b| b.space == self.primary)
                    .filter_map(Block::end)
                    .max()
                    .unwrap_or(0),
                length: 0x1000,
                readable: true,
                writable: false,
                executable: false,
                backing: Backing::Zero,
            });
        let (mode, offset, initialized) = match block.backing {
            Backing::File {
                offset,
                initialized,
            } => (0, offset, initialized),
            Backing::Zero => (1, 0, 0),
            Backing::Unavailable => (2, 0, 0),
        };
        let values = if split {
            vec![format!("{:x}", block.start + block.length / 2)]
        } else {
            vec![
                block.name,
                block.space,
                format!("{:x}", block.start),
                format!("{:x}", block.length),
                format!("{offset:x}"),
                format!("{initialized:x}"),
            ]
        };
        let fields: Vec<_> = values
            .into_iter()
            .map(|value| cx.new(|cx| InputState::new(window, cx).default_value(value)))
            .collect();
        fields[0].update(cx, |input, cx| input.focus(window, cx));
        self.editor = Some(Editor {
            index,
            split,
            fields,
            flags: [block.readable, block.writable, block.executable],
            mode,
        });
        self.error = None;
        cx.notify();
    }
    fn save_editor(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else {
            return;
        };
        let text = |i: usize| editor.fields[i].read(cx).value().to_string();
        let hex = |i: usize| {
            let text = text(i);
            u64::from_str_radix(text.trim().strip_prefix("0x").unwrap_or(text.trim()), 16)
                .map_err(|_| "Enter hexadecimal addresses, lengths and offsets".to_owned())
        };
        let make = || -> Result<Layout, String> {
            let mut layout = (*self.layout).clone();
            if editor.split {
                let index = editor.index.ok_or("Select a block to split")?;
                let (left, right) = layout.blocks[index].split(hex(0)?)?;
                layout.blocks.splice(index..=index, [left, right]);
            } else {
                let block = Block {
                    name: text(0),
                    space: text(1),
                    start: hex(2)?,
                    length: hex(3)?,
                    readable: editor.flags[0],
                    writable: editor.flags[1],
                    executable: editor.flags[2],
                    backing: match editor.mode {
                        0 => Backing::File {
                            offset: hex(4)?,
                            initialized: hex(5)?,
                        },
                        1 => Backing::Zero,
                        _ => Backing::Unavailable,
                    },
                };
                if let Some(index) = editor.index {
                    layout.blocks[index] = block;
                } else {
                    layout.blocks.push(block);
                }
            }
            layout.sort();
            layout.validate(&self.primary)?;
            Ok(layout)
        };
        match make() {
            Ok(layout) => self.commit(Some(layout), cx),
            Err(error) => {
                self.error = Some(error);
                cx.notify();
            }
        }
    }
    fn commit(&mut self, layout: Option<Layout>, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if !self.source_open(cx) {
            self.error =
                Some("The source program is closed. Reopen it before editing memory.".into());
            cx.notify();
            return;
        }
        let hub = panel_hub::hub(cx);
        let Some(baseline) = hub
            .read(cx)
            .expanded
            .get(&self.image)
            .map(|e| e.0.program.clone())
        else {
            self.error =
                Some("The source program is closed. Reopen it before editing memory.".into());
            cx.notify();
            return;
        };
        let Some(document) = knowledge_ui::snapshot(&self.image, cx) else {
            return;
        };
        if !knowledge_ui::ready(&self.image, cx) || document.revision() != self.revision {
            self.error = Some("Project changed or is busy. Cancel this edit and try again.".into());
            cx.notify();
            return;
        }
        let selection = if let Some(editor) = &self.editor {
            if !editor.split {
                let space = editor.fields[1].read(cx).value().to_string();
                let text = editor.fields[2].read(cx).value().to_string();
                u64::from_str_radix(text.trim().trim_start_matches("0x"), 16)
                    .ok()
                    .map(|start| (space, start))
            } else {
                self.selected
                    .and_then(|i| self.layout.blocks.get(i))
                    .map(|b| (b.space.clone(), b.start))
            }
        } else {
            self.selected
                .and_then(|i| self.layout.blocks.get(i))
                .map(|b| (b.space.clone(), b.start))
        };
        self.busy = true;
        self.error = None;
        let image = self.image.clone();
        let source = self.source.clone();
        let revision = self.revision;
        hub.update(cx, |hub, cx| {
            hub.knowledge.get_mut(&image).unwrap().busy = true;
            cx.notify();
        });
        let work = cx.background_executor().spawn(async move {
            document.edit_memory_layout(revision, &baseline, source.as_deref(), layout)
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            cx.update(|cx| {
                let error = knowledge_ui::finish(&image, result, false, cx);
                let _ = this.update(cx, |this, cx| {
                    this.busy = false;
                    this.error = error.clone();
                    if error.is_none() {
                        this.editor = None;
                    }
                    this.refresh(cx);
                    if error.is_none() {
                        this.reveal_selection = true;
                        this.selected = selection.and_then(|(space, start)| {
                            this.layout
                                .blocks
                                .iter()
                                .position(|b| b.space == space && b.start == start)
                        });
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        cx.notify();
    }
    fn inspect(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(block) = self.selected.and_then(|i| self.layout.blocks.get(i)) else {
            return;
        };
        let Some(view) = panel_hub::hub(cx)
            .read(cx)
            .classifications
            .get(&self.image)
            .and_then(|state| state.view_for_revision(self.revision))
            .cloned()
        else {
            return;
        };
        let mut context = self.context.clone();
        if block.space == self.primary {
            context.program = view.program;
        } else {
            let Some(overlay) = view
                .program
                .overlays
                .iter()
                .find(|o| o.address_space == block.space)
            else {
                return;
            };
            let program = kirin_domain::program::Program {
                raw_image: None,
                image: view.program.image.clone(),
                name: view.program.name.clone(),
                architecture: view.program.architecture.clone(),
                layout: view.program.layout,
                revision: view.program.revision,
                address_space: overlay.address_space.clone(),
                regions: overlay.regions.clone(),
                memory: overlay.memory.clone(),
                evidence: Default::default(),
                functions: Vec::new(),
                instructions: Vec::new(),
                data: Vec::new(),
                overlays: Vec::new(),
                analysis_exclusions: Vec::new(),
            };
            context.program = Arc::new(program);
        }
        context.selection = kirin_domain::Selection::Object(context.program.location(block.start));
        context.references = Arc::new(kirin_application::references::Index::new(&context.program));
        crate::bytes_ui::open(self.source_view.clone(), context, window, cx);
    }
}
impl Render for Manager {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.last_viewport != window.viewport_size() {
            self.last_viewport = window.viewport_size();
            self.reveal_selection = true;
        }
        if self.reveal_selection {
            if let Some(index) = self.selected {
                self.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
            }
            self.reveal_selection = false;
        }
        let ready = self.source_open(cx)
            && !self.busy
            && knowledge_ui::ready(&self.image, cx)
            && panel_hub::hub(cx)
                .read(cx)
                .expanded
                .contains_key(&self.image);
        let selected = self
            .selected
            .and_then(|i| self.layout.blocks.get(i))
            .cloned();
        let weak = cx.entity().downgrade();
        let layout = self.layout.clone();
        let selected_index = self.selected;
        let selection_locked = self.busy || self.editor.is_some();
        let labels = self.overview.labels.clone();
        let list = uniform_list(
            "memory-block-list",
            layout.blocks.len(),
            move |range, _, cx| {
                range
                    .map(|i| {
                        let block = &layout.blocks[i];
                        let weak = weak.clone();
                        div().h(px(44.)).px_2().child(
                            Button::new(("memory-block", i))
                                .ghost()
                                .disabled(selection_locked)
                                .selected(selected_index == Some(i))
                                .when(selected_index == Some(i), |button| {
                                    button.bg(cx.theme().selection)
                                })
                                .w_full()
                                .h(px(40.))
                                .child(
                                    div()
                                        .flex_col()
                                        .w_full()
                                        .text_left()
                                        .overflow_hidden()
                                        .child(
                                            div()
                                                .text_sm()
                                                .text_ellipsis()
                                                .child(labels[i].clone()),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(cx.theme().muted_foreground)
                                                .child(format!(
                                                    "{} · {:x}–{:x}",
                                                    block.space,
                                                    block.start,
                                                    block.end().unwrap_or(block.start)
                                                )),
                                        ),
                                )
                                .on_click(move |_, _, cx| {
                                    let _ = weak.update(cx, |this, cx| {
                                        if !this.busy && this.editor.is_none() {
                                            this.selected = Some(i);
                                            this.error = None;
                                            cx.notify();
                                        }
                                    });
                                }),
                        )
                    })
                    .collect::<Vec<_>>()
            },
        )
        .track_scroll(&self.scroll)
        .size_full();
        let mut detail = div()
            .id("memory-detail")
            .flex_1()
            .min_w_0()
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .overflow_y_scroll();
        if let Some(editor) = &self.editor {
            detail = detail.child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .mb_1()
                    .child(if editor.split {
                        "Split block"
                    } else if editor.index.is_some() {
                        "Edit block"
                    } else {
                        "Create block"
                    }),
            );
            let labels = if editor.split {
                vec!["Split address (hex)"]
            } else {
                vec![
                    "Name",
                    "Address space",
                    "Start address (hex)",
                    "Length (hex)",
                    "File offset (hex)",
                    "Initialized bytes (hex)",
                ]
            };
            for (index, title) in labels.into_iter().enumerate() {
                if index >= 4 && editor.mode != 0 {
                    continue;
                }
                detail = detail.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(
                            div()
                                .w(px(110.))
                                .flex_shrink_0()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(title),
                        )
                        .child(Input::new(&editor.fields[index]).disabled(self.busy)),
                );
            }
            if !editor.split {
                let mut permissions = div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(div().w(px(100.)).text_sm().child("Permissions"));
                for (index, title) in ["Read", "Write", "Execute"].into_iter().enumerate() {
                    permissions = permissions.child(
                        Button::new(("memory-permission", index))
                            .small()
                            .selected(editor.flags[index])
                            .label(title)
                            .disabled(self.busy)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(editor) = &mut this.editor {
                                    editor.flags[index] = !editor.flags[index];
                                    cx.notify();
                                }
                            })),
                    );
                }
                detail = detail.child(permissions);
                let mut modes = div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(div().w(px(100.)).text_sm().child("Backing"));
                for (index, title) in ["File", "Zero-filled", "Unavailable"]
                    .into_iter()
                    .enumerate()
                {
                    modes = modes.child(
                        Button::new(("memory-backing", index))
                            .small()
                            .selected(editor.mode == index as u8)
                            .label(title)
                            .disabled(self.busy)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(editor) = &mut this.editor {
                                    editor.mode = index as u8;
                                    cx.notify();
                                }
                            })),
                    );
                }
                detail = detail.child(modes);
            }
            detail = detail.child(div().text_xs().text_color(cx.theme().muted_foreground).child("File-backed blocks may have a zero-filled tail. Changing primary byte mappings disables decompilation until those mappings are restored."));
        } else if let Some(block) = selected {
            let inspect_ready = panel_hub::hub(cx)
                .read(cx)
                .classifications
                .get(&self.image)
                .is_some_and(|state| state.view_for_revision(self.revision).is_some());
            detail = detail
                .child(
                    div().text_lg().font_family("Noto Sans Mono").child(
                        self.selected
                            .and_then(|i| self.overview.labels.get(i))
                            .cloned()
                            .unwrap_or_else(|| block.name.clone()),
                    ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(format!(
                            "{} · {}",
                            block.space,
                            if block.space == self.primary {
                                "Primary address space"
                            } else {
                                "Overlay · not analyzed"
                            }
                        )),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .mt_2()
                        .child(
                            Button::new("edit-memory-block")
                                .small()
                                .label("Edit…")
                                .disabled(!ready)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.edit(this.selected, false, window, cx)
                                })),
                        )
                        .child(
                            Button::new("split-memory-block")
                                .small()
                                .label("Split…")
                                .disabled(!ready || block.length < 2)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.edit(this.selected, true, window, cx)
                                })),
                        )
                        .child(
                            Button::new("remove-memory-block")
                                .small()
                                .label("Remove")
                                .disabled(!ready)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(index) = this.selected {
                                        let mut layout = (*this.layout).clone();
                                        layout.blocks.remove(index);
                                        this.commit(Some(layout), cx);
                                    }
                                })),
                        )
                        .child(
                            Button::new("inspect-memory-block")
                                .small()
                                .label("Inspect bytes…")
                                .disabled(!inspect_ready)
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.inspect(window, cx)),
                                ),
                        ),
                )
                .child(div().mt_2().mb_1().h_px().bg(cx.theme().border))
                .child(property("Start", format!("0x{:x}", block.start), true, cx))
                .child(property(
                    "End (exclusive)",
                    format!("0x{:x}", block.end().unwrap_or(block.start)),
                    true,
                    cx,
                ))
                .child(property(
                    "Size",
                    format!("{} bytes", block.length),
                    false,
                    cx,
                ))
                .child(property(
                    "Permissions",
                    [
                        (block.readable, "Read"),
                        (block.writable, "Write"),
                        (block.executable, "Execute"),
                    ]
                    .into_iter()
                    .filter_map(|(enabled, name)| enabled.then_some(name))
                    .collect::<Vec<_>>()
                    .join(" · "),
                    false,
                    cx,
                ))
                .child(div().my_1().h_px().bg(cx.theme().border));
            match block.backing {
                Backing::File {
                    offset,
                    initialized,
                } => {
                    detail = detail
                        .child(property("Backing", "Original file".into(), false, cx))
                        .child(property("File offset", format!("0x{offset:x}"), true, cx))
                        .child(property(
                            "Initialized",
                            format!("{initialized} bytes"),
                            false,
                            cx,
                        ));
                    if initialized < block.length {
                        detail = detail.child(property(
                            "Zero-filled tail",
                            format!("{} bytes", block.length - initialized),
                            false,
                            cx,
                        ));
                    }
                }
                Backing::Zero => {
                    detail =
                        detail.child(property("Backing", "Zero-filled memory".into(), false, cx))
                }
                Backing::Unavailable => {
                    detail =
                        detail.child(property("Backing", "Bytes unavailable".into(), false, cx))
                }
            }
            detail = detail.child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("Layout changes are saved in the project and can be undone."),
            );
        } else {
            detail = detail.child("Select a memory block.");
        }
        let radii = gpui_kit::component::window_corner_radii(window, cx);
        div()
            .key_context("MemoryWindow")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .rounded_tl(radii.top_left)
            .rounded_tr(radii.top_right)
            .rounded_bl(radii.bottom_left)
            .rounded_br(radii.bottom_right)
            .on_action(cx.listener(|this, _: &CloseMemory, window, cx| {
                if this.editor.is_some() {
                    if !this.busy {
                        this.editor = None;
                        this.refresh(cx);
                        window.focus(&this.focus, cx);
                        cx.notify();
                    }
                } else {
                    window.remove_window();
                }
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .h_8()
                    .px_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .id("memory-drag")
                            .flex_1()
                            .text_sm()
                            .child(self.title.clone())
                            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                                window.start_window_move();
                                cx.stop_propagation();
                            }),
                    )
                    .child(
                        Button::new("close-memory")
                            .small()
                            .ghost()
                            .icon(IconName::Close)
                            .tooltip("Close memory blocks")
                            .on_click(|_, window, _| window.remove_window()),
                    ),
            )
            .child(self.render_map(cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .w(relative(0.34))
                            .flex_shrink_0()
                            .flex()
                            .flex_col()
                            .border_r_1()
                            .border_color(cx.theme().border)
                            .child(
                                div()
                                    .p_2()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex_1()
                                            .text_sm()
                                            .child(format!("{} blocks", self.layout.blocks.len())),
                                    )
                                    .child(
                                        Button::new("new-memory-block")
                                            .small()
                                            .icon(IconName::Plus)
                                            .label("New block")
                                            .disabled(!ready || self.editor.is_some())
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.edit(None, false, window, cx)
                                            })),
                                    ),
                            )
                            .child(div().flex_1().min_h_0().child(list)),
                    )
                    .child(detail),
            )
            .children(self.error.as_ref().map(|error| {
                div()
                    .px_3()
                    .py_2()
                    .text_sm()
                    .text_color(cx.theme().danger)
                    .child(error.clone())
            }))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .items_center()
                    .p_2()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        Button::new("memory-primary-action")
                            .label(if self.editor.is_some() {
                                "Save block"
                            } else {
                                "Restore loader layout"
                            })
                            .disabled(
                                !ready
                                    || (self.editor.is_none()
                                        && !knowledge_ui::snapshot(&self.image, cx).is_some_and(
                                            |d| {
                                                d.memory_layout(&self.context.program)
                                                    .ok()
                                                    .flatten()
                                                    .is_some()
                                            },
                                        )),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.editor.is_some() {
                                    this.save_editor(cx);
                                } else {
                                    this.commit(None, cx);
                                }
                            })),
                    )
                    .child(
                        Button::new("memory-secondary-action")
                            .ghost()
                            .label(if self.editor.is_some() {
                                "Cancel"
                            } else {
                                "Undo project edit"
                            })
                            .disabled(
                                self.busy
                                    || (self.editor.is_none()
                                        && (!ready
                                            || !knowledge_ui::snapshot(&self.image, cx)
                                                .is_some_and(|d| d.undo_label().is_some()))),
                            )
                            .on_click(cx.listener(|this, _, window, cx| {
                                if this.editor.is_some() {
                                    this.editor = None;
                                    this.error = None;
                                    this.refresh(cx);
                                    window.focus(&this.focus, cx);
                                    cx.notify();
                                } else {
                                    knowledge_ui::undo(this.context.clone(), cx);
                                }
                            })),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(if self.busy {
                                "Saving memory layout…"
                            } else {
                                "Original file unchanged"
                            }),
                    ),
            )
    }
}

fn property(label: &str, value: String, monospace: bool, cx: &App) -> Div {
    div()
        .flex()
        .gap_3()
        .items_start()
        .child(
            div()
                .w(px(110.))
                .flex_shrink_0()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(label.to_owned()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_sm()
                .when(monospace, |value| value.font_family("Noto Sans Mono"))
                .child(if value.is_empty() {
                    "None".into()
                } else {
                    value
                }),
        )
}
