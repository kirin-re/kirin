//! Import wizard for headerless images: processor, load address, then the
//! file's memory regions, all stored as the image's loader interpretation.
use crate::{
    region_editor::{FileChoice, Options, RegionEditor, RegionEvent},
    *,
};
use gpui_kit::component::{
    Icon, IconName, WindowExt,
    input::{Input, InputEvent, InputState},
    tab::{Tab, TabBar},
};
use kirin_application::memory_layout::{Backing, Block, Layout};
use kirin_domain::raw_image::{RawImage, RawRegion, TARGETS, instruction_sets};

impl Workspace {
    pub(crate) fn choose_raw(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let selection = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import as raw binary".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = selection.await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok(Ok(Some(paths))) => {
                    if let Some(path) = paths.into_iter().next() {
                        this.begin_import(path, true, window, cx);
                    }
                }
                Ok(Ok(None)) => {}
                error => {
                    this.show_banner(crate::Banner {
                        key: "open",
                        tone: crate::alerts::Tone::Error,
                        title: Some("Could not show the file picker".into()),
                        message: format!("{error:?}"),
                        retry: None,
                    });
                    cx.notify();
                }
            });
        })
        .detach();
    }
    pub(crate) fn raw_import_form(
        &mut self,
        path: PathBuf,
        detected: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let length = match std::fs::metadata(&path) {
            Ok(meta) => meta.len(),
            Err(error) => {
                let name = path
                    .file_name()
                    .unwrap_or(path.as_os_str())
                    .to_string_lossy();
                self.show_banner(crate::Banner {
                    key: "open",
                    tone: crate::alerts::Tone::Error,
                    title: Some(format!("Could not import {name}")),
                    message: error.to_string(),
                    retry: None,
                });
                cx.notify();
                return;
            }
        };
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search by name or language ID"));
        let fields =
            ["0", ""].map(|value| cx.new(|cx| InputState::new(window, cx).default_value(value)));
        let workspace = cx.weak_entity();
        let wizard = cx.new(|cx| ImportWizard {
            _search: cx.subscribe(&search, |this: &mut ImportWizard, search, event, cx| {
                if matches!(event, InputEvent::Change) {
                    this.matches = kirin_domain::raw_image::search(&search.read(cx).value());
                    // Searching selects the best match, so Enter takes it.
                    if !this.matches.contains(&this.target)
                        && let Some(&best) = this.matches.first()
                    {
                        this.target = best;
                    }
                    this.reveal = true;
                    cx.notify();
                }
            }),
            search,
            matches: (0..TARGETS.len()).collect(),
            // The catalog opens on the most common choice.
            target: kirin_domain::raw_image::target_index("x86:LE:64:default:gcc").unwrap_or(0),
            mode: 0,
            list: UniformListScrollHandle::new(),
            reveal: true,
            path,
            length,
            detected,
            focus: cx.focus_handle(),
            fields,
            workspace,
            step: 0,
            regions: None,
            others: Vec::new(),
            error: None,
        });
        let title = format!(
            "Import {} as raw binary",
            wizard
                .read(cx)
                .path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
        );
        // After the dialog takes focus, so typing goes to the search at once.
        let search = wizard.read(cx).search.clone();
        window.open_dialog(cx, move |dialog, _, _| {
            dialog
                .title(title.clone())
                .w(px(860.))
                .overlay_closable(false)
                .child(wizard.clone())
                // Enter advances a step rather than closing the dialog; the
                // last step's import closes it.
                .on_ok({
                    let wizard = wizard.clone();
                    move |_, window, cx| {
                        wizard.update(cx, |wizard, cx| wizard.next(window, cx));
                        false
                    }
                })
        });
        cx.defer_in(window, move |_, window, cx| {
            search.update(cx, |input, cx| input.focus(window, cx));
        });
    }
}

const STEPS: [&str; 3] = ["Processor", "Load address", "Memory regions"];

struct ImportWizard {
    path: PathBuf,
    length: u64,
    /// Opened because the file has no header, not by choice.
    detected: bool,
    /// Holds focus on steps without a text field, so Enter reaches the dialog.
    focus: FocusHandle,
    search: Entity<InputState>,
    _search: Subscription,
    /// Catalog indices matching the search.
    matches: Vec<usize>,
    target: usize,
    /// Instruction set on targets with several: automatic, then each named.
    mode: usize,
    list: UniformListScrollHandle,
    reveal: bool,
    /// Base and entry addresses.
    fields: [Entity<InputState>; 2],
    workspace: WeakEntity<Workspace>,
    step: usize,
    /// The regions draft and the base it was laid out at.
    regions: Option<(Entity<RegionEditor>, u64, Subscription)>,
    /// Other files regions read, with their lengths. Registered by identity,
    /// and embedded in the project the import creates.
    others: Vec<(FileChoice, u64)>,
    error: Option<String>,
}
fn address(text: &str, what: &str) -> Result<u64, String> {
    u64::from_str_radix(text.trim().strip_prefix("0x").unwrap_or(text.trim()), 16)
        .map_err(|_| format!("Enter the {what} in hexadecimal"))
}
impl ImportWizard {
    fn settings(&self, cx: &App) -> Result<RawImage, String> {
        let index = self.target;
        let base = address(self.fields[0].read(cx).value().as_ref(), "base address")?;
        let entry = self.fields[1].read(cx).value();
        let entry = if entry.trim().is_empty() {
            None
        } else {
            Some(address(entry.as_ref(), "entry point")?)
        };
        let target = TARGETS[index].1;
        let mut raw = RawImage {
            target: target.into(),
            isa: None,
            base,
            entry,
            block_name: "image".into(),
            writable: false,
            source_identity: String::new(),
            regions: vec![],
        };
        if let Some((editor, _, _)) = &self.regions {
            raw.regions = editor
                .read(cx)
                .layout()
                .blocks
                .iter()
                .map(|block| {
                    let (source, offset, initialized) = match &block.backing {
                        Backing::File {
                            source,
                            offset,
                            initialized,
                        } => (
                            source.clone(),
                            *offset,
                            (*initialized != block.length).then_some(*initialized),
                        ),
                        Backing::Zero | Backing::Unavailable => (None, 0, Some(0)),
                    };
                    RawRegion {
                        name: block.name.clone(),
                        offset,
                        length: block.length,
                        readable: block.readable,
                        writable: block.writable,
                        executable: block.executable,
                        // File-relative regions follow the base; stored this
                        // way, a plain partition keeps its identity.
                        // Another file's regions always have their own address.
                        address: (source.is_some() || block.start != base.wrapping_add(offset))
                            .then_some(block.start),
                        initialized,
                        source,
                    }
                })
                .collect();
            if let Some(first) = raw.regions.first() {
                raw.block_name = first.name.clone();
                raw.writable = first.writable;
            }
        }
        let sets = instruction_sets(target);
        raw.isa = match self.mode {
            _ if sets.is_empty() => None,
            0 => Some(self.automatic_mode(&raw).into()),
            mode => sets.get(mode - 1).map(|set| (*set).into()),
        };
        raw.validate_with(self.length, &|id| {
            self.others
                .iter()
                .find(|(file, _)| file.id.as_deref() == Some(id))
                .map(|(_, length)| *length)
        })?;
        Ok(raw)
    }
    /// The instruction set the bytes at the entry point look like, else (or
    /// without an entry) the processor's usual one. Reads at most 64 bytes of the file. Analysis
    /// still finds each function's own mode; this is where it starts.
    fn automatic_mode(&self, raw: &RawImage) -> &'static str {
        let offset = raw.entry.and_then(|entry| {
            raw.mapped_regions(self.length)
                .into_iter()
                .find_map(|region| {
                    let start = region.start(raw.base);
                    let delta = entry.checked_sub(start)?;
                    (delta < region.file_length()).then(|| region.offset + delta)
                })
        });
        let bytes = offset.and_then(|offset| {
            use std::io::{Read, Seek};
            let mut file = std::fs::File::open(&self.path).ok()?;
            file.seek(std::io::SeekFrom::Start(offset)).ok()?;
            let mut bytes = Vec::with_capacity(64);
            file.take(64).read_to_end(&mut bytes).ok()?;
            Some(bytes)
        });
        bytes
            .and_then(|bytes| {
                kirin_domain::raw_image::guess_arm_mode(
                    &bytes,
                    raw.entry.unwrap_or_default(),
                    raw.target.starts_with("ARM:BE:"),
                )
            })
            .unwrap_or_else(|| kirin_domain::raw_image::default_arm_mode(&raw.target))
    }
    /// The regions step starts as one readable, executable region covering
    /// the file, and follows later base changes.
    fn prepare_regions(&mut self, base: u64, window: &mut Window, cx: &mut Context<Self>) {
        match &mut self.regions {
            Some((editor, previous, _)) if *previous != base => {
                // Regions placed with the file move with the base; regions
                // given their own address, such as RAM, stay where they are.
                let old = *previous;
                *previous = base;
                editor.update(cx, |editor, cx| {
                    let mut layout = (**editor.layout()).clone();
                    for block in &mut layout.blocks {
                        if let Backing::File {
                            source: None,
                            offset,
                            ..
                        } = block.backing
                            && block.start == old.wrapping_add(offset)
                        {
                            block.start = base.wrapping_add(offset);
                        }
                    }
                    layout.sort();
                    editor.set_layout(layout, cx);
                });
            }
            Some(_) => {}
            None => {
                let layout = Layout {
                    version: 1,
                    blocks: vec![Block {
                        name: "image".into(),
                        space: "ram".into(),
                        start: base,
                        length: self.length,
                        readable: true,
                        writable: false,
                        executable: true,
                        backing: Backing::File {
                            source: None,
                            offset: 0,
                            initialized: self.length,
                        },
                    }],
                };
                let editor = cx.new(|_| {
                    RegionEditor::new(
                        layout,
                        "ram".into(),
                        Some(0),
                        Options {
                            structure: true,
                            spaces: false,
                        },
                    )
                });
                let name = self
                    .path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                editor.update(cx, |editor, cx| {
                    editor.set_files(
                        vec![FileChoice {
                            id: None,
                            name: format!("{name} (imported)"),
                        }],
                        None,
                        window,
                        cx,
                    )
                });
                // A local draft: accept each change at once.
                let subscription = cx.subscribe_in(
                    &editor,
                    window,
                    |this: &mut Self, editor, event, window, cx| match event {
                        RegionEvent::Commit(layout) => {
                            let layout = layout.clone();
                            editor.update(cx, |editor, cx| {
                                editor.set_layout(layout, cx);
                                editor.finished(Ok(()), window, cx);
                            });
                        }
                        RegionEvent::AddFile => this.add_file(window, cx),
                    },
                );
                self.regions = Some((editor, base, subscription));
            }
        }
    }
    /// Asks for another file for regions to read, hashing it on a worker.
    fn add_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let selection = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Add file".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = selection.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let Ok(work) = this.update(cx, |_, cx| {
                cx.background_executor().spawn(async move {
                    kirin_application::project::identify(&path)
                        .map(|file| (file.id, file.name, file.size))
                })
            }) else {
                return;
            };
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let Some((editor, _, _)) = &this.regions else {
                    return;
                };
                let editor = editor.clone();
                match result {
                    Ok((id, name, length)) => {
                        if !this
                            .others
                            .iter()
                            .any(|(f, _)| f.id.as_deref() == Some(&id))
                        {
                            this.others.push((
                                FileChoice {
                                    id: Some(id.clone()),
                                    name,
                                },
                                length,
                            ));
                        }
                        let mut files = vec![editor.read(cx).files()[0].clone()];
                        files.extend(this.others.iter().map(|(file, _)| file.clone()));
                        editor.update(cx, |editor, cx| {
                            editor.show_error(None, cx);
                            editor.set_files(files, Some(id), window, cx)
                        });
                    }
                    Err(error) => {
                        editor.update(cx, |editor, cx| editor.show_error(Some(error), cx))
                    }
                }
            });
        })
        .detach();
    }
    fn next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Enter in a region's form belongs to that form.
        if self.step == 2
            && self
                .regions
                .as_ref()
                .is_some_and(|(editor, _, _)| editor.read(cx).editing())
        {
            return;
        }
        if self.step == 1 {
            match self.settings(cx) {
                Ok(raw) => self.prepare_regions(raw.base, window, cx),
                Err(error) => {
                    self.error = Some(error);
                    cx.notify();
                    return;
                }
            }
        }
        if self.step == 2 {
            return self.import(window, cx);
        }
        self.step += 1;
        self.error = None;
        if self.step == 1 {
            self.fields[0].update(cx, |input, cx| input.focus(window, cx));
        } else {
            self.focus.focus(window, cx);
        }
        cx.notify();
    }
    fn back(&mut self, cx: &mut Context<Self>) {
        if self
            .regions
            .as_ref()
            .is_some_and(|(editor, _, _)| editor.read(cx).editing())
        {
            return;
        }
        self.step = self.step.saturating_sub(1);
        self.error = None;
        cx.notify();
    }
    fn import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.settings(cx) {
            Ok(raw) => {
                let path = self.path.clone();
                let _ = self.workspace.update(cx, |workspace, cx| {
                    workspace.open_with_raw(path, Some(raw), window, cx)
                });
                window.close_dialog(cx);
            }
            Err(error) => {
                self.error = Some(error);
                cx.notify();
            }
        }
    }
    fn render_targets(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if self.matches.is_empty() {
            return div()
                .p_3()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child("No processor matches this search.")
                .into_any_element();
        }
        if std::mem::take(&mut self.reveal)
            && let Some(row) = self.matches.iter().position(|&i| i == self.target)
        {
            self.list.scroll_to_item(row, ScrollStrategy::Center);
        }
        let matches = self.matches.clone();
        let selected = self.target;
        let weak = cx.entity().downgrade();
        div()
            .flex_1()
            .min_h_0()
            .border_1()
            .border_color(cx.theme().border)
            .rounded(cx.theme().radius)
            .p_1()
            .child(
                uniform_list("raw-targets", matches.len(), move |range, _, cx| {
                    range
                        .map(|row| {
                            let index = matches[row];
                            let (name, id) = TARGETS[index]
                                .0
                                .split_once(" — ")
                                .unwrap_or((TARGETS[index].0, ""));
                            let weak = weak.clone();
                            div()
                                .id(("raw-target", index))
                                .w_full()
                                .h(px(28.))
                                .px_2()
                                .flex()
                                .items_center()
                                .gap_3()
                                .rounded(cx.theme().radius)
                                .text_sm()
                                .cursor_pointer()
                                .when(index == selected, |row| row.bg(cx.theme().selection))
                                .when(index != selected, |row| {
                                    row.hover(|row| row.bg(cx.theme().muted.opacity(0.5)))
                                })
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_ellipsis()
                                        .child(name.to_owned()),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .text_xs()
                                        .font_family("Noto Sans Mono")
                                        .text_color(cx.theme().muted_foreground)
                                        .child(id.to_owned()),
                                )
                                .on_click(move |event, window, cx| {
                                    let _ = weak.update(cx, |this, cx| {
                                        this.target = index;
                                        this.error = None;
                                        if event.click_count() > 1 {
                                            this.next(window, cx);
                                        }
                                        cx.notify();
                                    });
                                })
                        })
                        .collect::<Vec<_>>()
                })
                .track_scroll(&self.list)
                .size_full(),
            )
            .into_any_element()
    }
    fn render_steps(&self, cx: &App) -> Div {
        let mut row = div().flex().items_center().gap_2();
        for (index, label) in STEPS.into_iter().enumerate() {
            if index > 0 {
                row = row.child(div().flex_1().h_px().bg(cx.theme().border));
            }
            let current = index == self.step;
            let done = index < self.step;
            row = row.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_sm()
                    .text_color(if current || done {
                        cx.theme().foreground
                    } else {
                        cx.theme().muted_foreground
                    })
                    .child(
                        div()
                            .size(px(22.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .text_xs()
                            .border_1()
                            .when(current, |dot| {
                                dot.bg(cx.theme().primary)
                                    .border_color(cx.theme().primary)
                                    .text_color(cx.theme().primary_foreground)
                            })
                            .when(!current, |dot| dot.border_color(cx.theme().border))
                            .child(if done {
                                Icon::new(IconName::Check).size_3().into_any_element()
                            } else {
                                (index + 1).to_string().into_any_element()
                            }),
                    )
                    .child(label),
            );
        }
        row
    }
}
impl Render for ImportWizard {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let hint = |text: &str, cx: &App| {
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(text.to_owned())
        };
        let label = |text: &str| {
            div()
                .text_sm()
                .font_weight(FontWeight::MEDIUM)
                .child(text.to_owned())
        };
        let content = match self.step {
            0 => div()
                .size_full()
                .flex()
                .flex_col()
                .gap_2()
                .child(Input::new(&self.search).prefix(
                    Icon::new(IconName::Search).text_color(cx.theme().muted_foreground),
                ))
                .child(self.render_targets(cx)),
            1 => div()
                .flex()
                .flex_col()
                .gap_2()
                .child(label("Base address (hex)"))
                .child(Input::new(&self.fields[0]))
                .child(hint("Where the first byte of the file is loaded.", cx))
                .child(div().h_2())
                .child(label("Entry point (hex, optional)"))
                .child(Input::new(&self.fields[1]))
                .child(hint(
                    "Analysis starts here. Leave blank to open the bytes unanalysed and disassemble where you choose.",
                    cx,
                ))
                .when(!instruction_sets(TARGETS[self.target].1).is_empty(), |form| {
                    form.child(div().h_2())
                        .child(label("Instruction set"))
                        .child(div().flex().child(
                            TabBar::new("raw-import-mode")
                                .small()
                                .segmented()
                                .selected_index(self.mode)
                                .children(
                                    ["Automatic", "ARM", "Thumb"]
                                        .map(|label| Tab::new().label(label)),
                                )
                                .on_click(cx.listener(|this, index: &usize, _, cx| {
                                    this.mode = *index;
                                    this.error = None;
                                    cx.notify();
                                })),
                        ))
                        .child(hint(
                            "The default mode. Automatic reads the instructions at the entry point. Analysis finds each function's own mode either way.",
                            cx,
                        ))
                }),
            _ => div()
                .flex()
                .flex_col()
                .gap_2()
                .child(hint(
                    "Split the file into named regions, add RAM, or leave parts of the file unmapped. You can change them later from the Inventory.",
                    cx,
                ))
                .child(
                    div()
                        .h(px(400.))
                        .border_1()
                        .border_color(cx.theme().border)
                        .rounded(cx.theme().radius)
                        .overflow_hidden()
                        .children(self.regions.as_ref().map(|(editor, _, _)| editor.clone())),
                ),
        };
        let editing = self
            .regions
            .as_ref()
            .is_some_and(|(editor, _, _)| self.step == 2 && editor.read(cx).editing());
        div()
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(if self.step == 0 && self.detected {
                        format!(
                            "{} bytes with no executable header. Choose how to load them.",
                            self.length
                        )
                    } else if self.step == 0 {
                        format!("{} bytes", self.length)
                    } else {
                        let processor = TARGETS[self.target].0;
                        let name = processor.split_once(" — ").map_or(processor, |(n, _)| n);
                        format!("{} bytes, {name}", self.length)
                    }),
            )
            .child(self.render_steps(cx))
            // One height for every step, so the buttons stay put.
            .child(div().h(px(440.)).child(content))
            .children(
                self.error
                    .clone()
                    .map(|error| div().text_sm().text_color(cx.theme().danger).child(error)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .pt_3()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        Button::new("raw-import-cancel")
                            .ghost()
                            .label("Cancel")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("raw-import-back")
                            .ghost()
                            .icon(IconName::ChevronLeft)
                            .label("Back")
                            .disabled(self.step == 0 || editing)
                            .on_click(cx.listener(|this, _, _, cx| this.back(cx))),
                    )
                    .child(
                        Button::new("raw-import-next")
                            .primary()
                            .label(if self.step == 2 { "Import" } else { "Next" })
                            .disabled(editing)
                            .on_click(cx.listener(|this, _, window, cx| this.next(window, cx))),
                    ),
            )
    }
}
