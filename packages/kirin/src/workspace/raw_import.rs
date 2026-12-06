//! Import wizard for headerless images.
//!
//! The wizard asks for the processor, then the memory map that says where each part of the
//! file is loaded. Both are stored as the loader interpretation of the image. The Analysis
//! dialog asks where analysis starts.

use super::*;
use crate::widgets::region_editor::{FileChoice, Options, RegionEditor, RegionEvent};
use gpui_kit::component::{
    Icon, IconName, WindowExt,
    input::{Input, InputEvent, InputState},
    tab::{Tab, TabBar},
};
use kirin_app::memory::layout::{Backing, Block, Layout};
use kirin_core::{
    load_address_guess::{Evidence, LoadAddressGuess},
    raw_image::{RawImage, RawRegion, TARGETS, instruction_sets},
};

/// Index of the processor step in the import wizard.
const PROCESSOR: usize = 0;

/// Index of the memory map step in the import wizard.
const MEMORY: usize = 1;

impl Workspace {
    pub(super) fn choose_raw(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
                    this.show_banner(super::Banner {
                        key: "open",
                        tone: crate::widgets::alerts::Tone::Error,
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
    pub(super) fn raw_import_form(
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
                self.show_banner(super::Banner {
                    key: "open",
                    tone: crate::widgets::alerts::Tone::Error,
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
        let workspace = cx.weak_entity();
        let wizard = cx.new(|cx| ImportWizard {
            _search: cx.subscribe(&search, |this: &mut ImportWizard, search, event, cx| {
                if matches!(event, InputEvent::Change) {
                    this.matches = kirin_core::raw_image::search(&search.read(cx).value());

                    // Searching selects the best match, so Enter accepts it.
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
            // The processor list opens on the most common choice.
            target: kirin_core::raw_image::target_index("x86:LE:64:default:gcc").unwrap_or(0),
            mode: 0,
            list: UniformListScrollHandle::new(),
            reveal: true,
            path,
            length,
            detected,
            focus: cx.focus_handle(),
            workspace,
            step: 0,
            regions: None,
            guess: None,
            guessing: None,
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

        // Runs after the dialog takes focus, so typing goes to the search immediately.
        let search = wizard.read(cx).search.clone();
        window.open_dialog(cx, move |dialog, _, _| {
            dialog
                .title(title.clone())
                .w(px(860.))
                .overlay_closable(false)
                .child(wizard.clone())
                // Enter advances a step instead of closing the dialog. The import on the last
                // step closes it.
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

const STEPS: [&str; 2] = ["Processor", "Memory map"];

struct ImportWizard {
    path: PathBuf,
    length: u64,

    /// If true, the wizard opened because the file has no header, not by the user's choice.
    detected: bool,

    /// Holds focus on steps without a text field, so Enter reaches the dialog.
    focus: FocusHandle,
    search: Entity<InputState>,
    _search: Subscription,

    /// Catalog indices matching the search.
    matches: Vec<usize>,
    target: usize,

    /// Instruction set choice on targets with several: 0 is automatic, then each named set.
    mode: usize,
    list: UniformListScrollHandle,
    reveal: bool,
    workspace: WeakEntity<Workspace>,
    step: usize,

    /// Memory map draft, created when the memory map step is first reached.
    regions: Option<(Entity<RegionEditor>, Subscription)>,

    /// Load address guess for a processor, by catalog index.
    ///
    /// The guess is `None` when no address stands out.
    guess: Option<(usize, Option<LoadAddressGuess>)>,

    /// Guess in progress and the catalog index of its processor.
    guessing: Option<(usize, Task<()>)>,

    /// Other files that regions read, with their lengths.
    ///
    /// They are registered by identity and embedded in the project that the import creates.
    others: Vec<(FileChoice, u64)>,
    error: Option<String>,
}
impl ImportWizard {
    fn settings(&self, cx: &App) -> Result<RawImage, String> {
        let target = TARGETS[self.target].1;
        let mut raw = RawImage::whole_file(target, "", 0, self.length);

        if let Some((editor, _)) = &self.regions {
            raw.regions = editor
                .read(cx)
                .layout()
                .blocks
                .iter()
                .map(|block| {
                    let (source, offset, initialized, volatile) = match &block.backing {
                        Backing::File {
                            source,
                            offset,
                            initialized,
                        } => (
                            source.clone(),
                            *offset,
                            (*initialized != block.length).then_some(*initialized),
                            false,
                        ),
                        Backing::Zero | Backing::Unavailable => (None, 0, Some(0), false),
                        Backing::Mmio => (None, 0, Some(0), true),
                    };
                    RawRegion {
                        name: block.name.clone(),
                        offset,
                        length: block.length,
                        readable: block.readable,
                        writable: block.writable,
                        executable: block.executable,
                        address: block.start,
                        initialized,
                        source,
                        volatile,
                    }
                })
                .collect();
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

    /// Returns the instruction set that the first code in the imported file looks like.
    ///
    /// Falls back to the usual instruction set of the processor. Reads at most 64 bytes of
    /// the file. Analysis still finds the mode of each function, and this only sets where
    /// it starts.
    fn automatic_mode(&self, raw: &RawImage) -> &'static str {
        let code = raw
            .regions
            .iter()
            .filter(|region| region.executable && region.source.is_none())
            .filter(|region| region.file_length() > 0)
            .min_by_key(|region| region.address);
        let bytes = code.and_then(|region| {
            use std::io::{Read, Seek};
            let mut file = std::fs::File::open(&self.path).ok()?;
            file.seek(std::io::SeekFrom::Start(region.offset)).ok()?;
            let mut bytes = Vec::with_capacity(64);
            file.take(64.min(region.file_length()))
                .read_to_end(&mut bytes)
                .ok()?;
            Some((bytes, region.address))
        });
        bytes
            .and_then(|(bytes, address)| {
                kirin_core::raw_image::guess_arm_mode(
                    &bytes,
                    address,
                    raw.target.starts_with("ARM:BE:"),
                )
            })
            .unwrap_or_else(|| kirin_core::raw_image::default_arm_mode(&raw.target))
    }

    /// Creates the memory map draft, once.
    ///
    /// The map starts as the whole file in one readable, executable region at address zero.
    /// The region opens with its start selected, so typing the load address and pressing
    /// Enter places it.
    fn prepare_regions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.regions.is_some() {
            return;
        }
        let layout = Layout {
            version: 1,
            blocks: vec![Block {
                name: "image".into(),
                space: "ram".into(),
                start: 0,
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
        let editor = cx.new(|cx| {
            RegionEditor::new(
                layout,
                "ram".into(),
                Some(0),
                Options {
                    structure: true,
                    spaces: false,
                    mmio: true,
                },
                cx,
            )
        });
        let name = self
            .path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let length = self.length;
        editor.update(cx, |editor, cx| {
            editor.set_files(
                vec![FileChoice {
                    id: None,
                    name: format!("{name} (imported)"),
                    length: Some(length),
                }],
                None,
                window,
                cx,
            );
            editor.edit_start(window, cx);
        });

        // The map is a local draft, so each change is accepted immediately.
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
        self.regions = Some((editor, subscription));
    }

    /// Asks for another file for regions to read and identifies it on a background thread.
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
                    kirin_app::project::identify(&path).map(|file| (file.id, file.name, file.size))
                })
            }) else {
                return;
            };
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let Some((editor, _)) = &this.regions else {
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
                                    length: Some(length),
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
        // While a region form is open, Enter belongs to that form.
        if self.editing(cx) {
            return;
        }
        if self.step == MEMORY {
            return self.import(window, cx);
        }
        self.step = MEMORY;
        self.error = None;
        self.focus.focus(window, cx);
        self.prepare_regions(window, cx);
        self.start_guess(window, cx);
        cx.notify();
    }

    /// Guesses the load address for the chosen processor on a background thread.
    ///
    /// The guess runs once per processor. It fills in the map start only while the map is
    /// still the whole file at zero, see `untouched`.
    fn start_guess(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.target;

        if self.guess.as_ref().is_some_and(|(t, _)| *t == target)
            || self.guessing.as_ref().is_some_and(|(t, _)| *t == target)
        {
            return;
        }
        let path = self.path.clone();
        let id = TARGETS[target].1;
        let work = cx.background_executor().spawn(async move {
            use std::io::Read;
            let mut bytes = Vec::new();
            std::fs::File::open(&path)
                .ok()?
                .take(kirin_core::load_address_guess::READ_LIMIT as u64)
                .read_to_end(&mut bytes)
                .ok()?;
            kirin_core::load_address_guess::guess(&bytes, id)
        });
        let task = cx.spawn_in(window, async move |this, cx| {
            let found = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.guessing = None;
                this.guess = Some((target, found));

                if let Some(found) = found
                    && this.target == target
                    && this.untouched(cx)
                    && let Some((editor, _)) = &this.regions
                {
                    editor.update(cx, |editor, cx| {
                        editor.propose_start(found.address, false, window, cx)
                    });
                }
                cx.notify();
            });
        });
        self.guessing = Some((target, task));
    }

    /// Returns `true` if the map is still a single region holding the file at address zero.
    fn untouched(&self, cx: &App) -> bool {
        self.regions.as_ref().is_some_and(|(editor, _)| {
            matches!(
                editor.read(cx).layout().blocks.as_slice(),
                [Block {
                    start: 0,
                    backing: Backing::File {
                        source: None,
                        offset: 0,
                        ..
                    },
                    ..
                }]
            )
        })
    }

    /// Returns `true` if every region from the imported file starts where `address` puts it.
    fn placed_at(&self, address: u64, cx: &App) -> bool {
        self.regions.as_ref().is_some_and(|(editor, _)| {
            editor
                .read(cx)
                .layout()
                .blocks
                .iter()
                .all(|block| match block.backing {
                    Backing::File {
                        source: None,
                        offset,
                        ..
                    } => address.checked_add(offset) == Some(block.start),
                    _ => true,
                })
        })
    }

    /// Moves every region from the imported file so that the file loads at `address`.
    fn use_guess(&mut self, address: u64, cx: &mut Context<Self>) {
        let Some((editor, _)) = &self.regions else {
            return;
        };
        editor.update(cx, |editor, cx| {
            let mut layout = (**editor.layout()).clone();

            for block in &mut layout.blocks {
                if let Backing::File {
                    source: None,
                    offset,
                    ..
                } = block.backing
                    && let Some(start) = address.checked_add(offset)
                {
                    block.start = start;
                }
            }
            editor.set_layout(layout, cx);
        });
        self.error = None;
        cx.notify();
    }

    fn editing(&self, cx: &App) -> bool {
        self.regions
            .as_ref()
            .is_some_and(|(editor, _)| editor.read(cx).editing())
    }

    fn back(&mut self, cx: &mut Context<Self>) {
        if self.editing(cx) {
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
                                        .font_family(cx.theme().mono_font_family.clone())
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

    /// Renders the guessed load address as a banner with a button to use it.
    ///
    /// Returns `None` while guessing or when no address stands out.
    fn render_guess(&self, cx: &mut Context<Self>) -> Option<Div> {
        let found = self
            .guess
            .as_ref()
            .filter(|(target, _)| *target == self.target)
            .and_then(|(_, found)| *found)?;
        let evidence = match found.evidence {
            Evidence::Calls => format!("{} calls there land just after a return.", found.matches),
            Evidence::Strings => format!(
                "{} pointers there lead to the start of a string.",
                found.matches
            ),
            Evidence::VectorTable { handlers } => format!(
                "{} of {handlers} vector table handlers start with an instruction there.",
                found.matches
            ),
        };
        let address = found.address;
        Some(
            crate::widgets::alerts::strip(
                crate::widgets::alerts::Tone::Info,
                Some(format!("Likely loaded at 0x{address:x}").into()),
                evidence,
                crate::widgets::alerts::Density::Compact,
                cx,
            )
            // While a region form is open, its own fields take the change instead.
            .when(!self.editing(cx) && !self.placed_at(address, cx), |strip| {
                strip.child(
                    Button::new("raw-import-use-guess")
                        .xsmall()
                        .outline()
                        .label("Use")
                        .on_click(cx.listener(move |this, _, _, cx| this.use_guess(address, cx))),
                )
            }),
        )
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
            PROCESSOR => div()
                .size_full()
                .flex()
                .flex_col()
                .gap_2()
                .child(Input::new(&self.search).prefix(
                    Icon::new(IconName::Search).text_color(cx.theme().muted_foreground),
                ))
                .child(self.render_targets(cx))
                .when(!instruction_sets(TARGETS[self.target].1).is_empty(), |step| {
                    step.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .pt_1()
                            .child(label("Instruction set"))
                            .child(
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
                            ),
                    )
                    .child(hint(
                        "The default mode. Automatic reads the first code. Analysis finds each function's own mode either way.",
                        cx,
                    ))
                }),
            _ => div()
                .size_full()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .border_1()
                        .border_color(cx.theme().border)
                        .rounded(cx.theme().radius)
                        .overflow_hidden()
                        .children(self.render_guess(cx))
                        .child(
                            div().flex_1().min_h_0().children(
                                self.regions.as_ref().map(|(editor, _)| editor.clone()),
                            ),
                        ),
                ),
        };
        let editing = self.step == MEMORY && self.editing(cx);
        div()
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(if self.step == PROCESSOR && self.detected {
                        format!(
                            "{} bytes with no executable header. Select the architecture of your binary.",
                            self.length
                        )
                    } else if self.step == PROCESSOR {
                        format!("{} bytes", self.length)
                    } else {
                        let processor = TARGETS[self.target].0;
                        let name = processor.split_once(" — ").map_or(processor, |(n, _)| n);
                        format!("{} bytes, {name}", self.length)
                    }),
            )
            .child(self.render_steps(cx))

            // Every step has the same height, so the buttons stay in place. Where the window
            // has room, it fits a whole region form with the banner. The dialog title, steps
            // and buttons take about 300 px more, and the form scrolls in smaller windows.
            .child(
                div()
                    .h((window.viewport_size().height - px(300.)).clamp(px(440.), px(648.)))
                    .child(content),
            )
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
                            .disabled(self.step == PROCESSOR || editing)
                            .on_click(cx.listener(|this, _, _, cx| this.back(cx))),
                    )
                    .child(
                        Button::new("raw-import-next")
                            .primary()
                            .label(if self.step == MEMORY {
                                "Import"
                            } else {
                                "Next"
                            })
                            .disabled(editing)
                            .on_click(cx.listener(|this, _, window, cx| this.next(window, cx))),
                    ),
            )
    }
}
