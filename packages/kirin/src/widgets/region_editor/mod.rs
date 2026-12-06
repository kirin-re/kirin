//! Provides the memory region list, overview and editing pages.
//!
//! The Memory regions window uses it to edit the project, and the raw-import wizard uses it to
//! edit a local draft. The host owns persistence. It receives `RegionEvent::Commit` and reports
//! the outcome through `RegionEditor::finished`.

mod map;

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    component::{
        ActiveTheme, Disableable, Icon, IconName, IndexPath, Selectable, Sizable,
        button::{Button, ButtonVariants},
        input::{Input, InputEvent, InputState},
        select::{SearchableVec, Select, SelectEvent, SelectState},
        tab::{Tab, TabBar},
    },
    *,
};
use kirin_app::memory::{
    layout::{Backing, Block, Layout},
    overview::Overview,
};
use std::sync::Arc;

/// Controls which changes a host lets users make.
#[derive(Clone, Copy)]
pub struct Options {
    /// If true, users can create and remove regions and change addresses and backing.
    pub structure: bool,

    /// If true, overlay address spaces and unavailable backing are offered.
    ///
    /// A raw import lays out a single address space from its file and zero-filled memory, so
    /// it leaves this off.
    pub spaces: bool,

    /// If true, MMIO backing is offered for memory-mapped I/O registers.
    ///
    /// Only a raw import hands its memory to the decompiler, which is what MMIO backing
    /// changes, so only it turns this on.
    pub mmio: bool,
}

/// Request that a region editor sends to its host.
pub enum RegionEvent {
    /// The user saved an edit that produces this layout.
    Commit(Layout),

    /// The user asked to add a file to back regions with.
    ///
    /// The host chooses and embeds the file, then calls `set_files` with it selected.
    AddFile,
}

/// File that regions can read their bytes from.
#[derive(Clone, Debug, PartialEq)]
pub struct FileChoice {
    /// Content identity of the file, or `None` for the program's own file.
    pub id: Option<String>,
    pub name: String,

    /// Length of the file in bytes, if known.
    ///
    /// By default, a region backed by this file reads as many bytes as fit.
    pub length: Option<u64>,
}

// Backing choices of the edit form, in the order of its backing tabs.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    File,
    Zero,
    Mmio,
    Unavailable,
}

impl Kind {
    fn label(self) -> &'static str {
        match self {
            Kind::File => "File",
            Kind::Zero => "Zero-filled",
            Kind::Mmio => "MMIO",
            Kind::Unavailable => "Unavailable",
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Edit,
    Create,
    Split,
}

struct Form {
    page: Page,
    index: Option<usize>,

    /// Input fields in order: name, space, start, length, file offset and bytes read.
    ///
    /// The split page has a single field for the split address.
    fields: Vec<Entity<InputState>>,
    permissions: [bool; 3],
    backing: Kind,

    /// Picker for the editor file that backs the region.
    file: Entity<SelectState<SearchableVec<String>>>,
    _file: Subscription,

    /// Byte count that the editor last filled into the bytes-read field.
    ///
    /// While the field still holds this value, a change to the length, offset, file or backing
    /// fills it in again. `None` once the user has written their own value.
    auto: Option<u64>,
    _subscriptions: Vec<Subscription>,
}

/// Region list, overview map and edit pages for a memory layout.
pub struct RegionEditor {
    /// Focus held while no form field has focus, so keys such as Enter reach the host dialog.
    focus: FocusHandle,
    options: Options,
    primary: String,
    layout: Arc<Layout>,
    overview: Overview,
    map_bounds: Bounds<Pixels>,
    last_viewport: Size<Pixels>,
    map_hover: Option<usize>,
    scroll: UniformListScrollHandle,
    reveal_selection: bool,
    selected: Option<usize>,
    form: Option<Form>,

    /// Selection to restore once the host publishes a committed layout.
    pending: Option<(String, u64)>,

    /// Files that regions can read. The program's own file comes first, and the list is
    /// never empty.
    files: Vec<FileChoice>,
    busy: bool,
    ready: bool,
    error: Option<String>,
}

impl EventEmitter<RegionEvent> for RegionEditor {}

/// Returns the colors for read, write and execute used by the overview map.
pub fn permission_colors(cx: &App) -> [Hsla; 3] {
    [cx.theme().info, cx.theme().warning, cx.theme().success]
}

const PERMISSIONS: [&str; 3] = ["Read", "Write", "Execute"];

impl RegionEditor {
    /// Creates an editor for `layout` with the selected file and form options.
    pub fn new(
        layout: Layout,
        primary: String,
        selected: Option<usize>,
        options: Options,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            focus: cx.focus_handle(),
            options,
            primary,
            overview: Overview::new(&layout),
            selected: selected.or((!layout.blocks.is_empty()).then_some(0)),
            layout: Arc::new(layout),
            map_bounds: Bounds::default(),
            last_viewport: Size::default(),
            map_hover: None,
            scroll: UniformListScrollHandle::new(),
            reveal_selection: true,
            form: None,
            pending: None,
            files: vec![FileChoice {
                id: None,
                name: "Original file".into(),
                length: None,
            }],
            busy: false,
            ready: true,
            error: None,
        }
    }

    /// Replaces the files that regions can read, with the program's own file first.
    ///
    /// An open form keeps its chosen file, or switches to `select` if given. An empty list is
    /// ignored.
    pub fn set_files(
        &mut self,
        files: Vec<FileChoice>,
        select: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if files.is_empty() {
            return;
        }
        let current = self.form.as_ref().and_then(|form| {
            let row = form.file.read(cx).selected_index(cx)?.row;
            self.files.get(row).map(|file| file.id.clone())
        });
        self.files = files;

        if let Some(form) = &mut self.form {
            if select.is_some() {
                form.backing = Kind::File;
            }
            let wanted = select.map(Some).or(current).unwrap_or(None);
            let row = self.files.iter().position(|f| f.id == wanted).unwrap_or(0);
            form.file = file_picker(&self.files, row, window, cx);
            form._file = watch_file(&form.file, window, cx);
        }
        self.refill(window, cx);
        cx.notify();
    }

    /// Opens the edit page of the selected region with its start address selected.
    ///
    /// Typing then replaces the start address.
    pub fn edit_start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || !self.ready || self.form.is_some() || self.selected.is_none() {
            return;
        }
        self.open(Page::Edit, window, cx);
        if let Some(form) = &self.form
            && let Some(start) = form.fields.get(2)
        {
            start.update(cx, |input, cx| {
                input.focus(window, cx);
                input.select_all(window, cx);
            });
        }
    }

    /// Writes `start` into the start field of the open edit page.
    ///
    /// The field is only written while it still holds the current start of the region, unless
    /// `force` is true. The new text is selected if the field has focus.
    ///
    /// Returns `true` if the field was written.
    pub fn propose_start(
        &mut self,
        start: u64,
        force: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(form) = &self.form else {
            return false;
        };
        let Some(block) = form.index.and_then(|i| self.layout.blocks.get(i)) else {
            return false;
        };
        let field = form.fields[2].clone();

        if form.page != Page::Edit
            || (!force && parse_hex(&field.read(cx).value()) != Some(block.start))
        {
            return false;
        }
        let focused = field.read(cx).focus_handle(cx).is_focused(window);
        field.update(cx, |input, cx| {
            input.set_value(format!("{start:x}"), window, cx);

            if focused {
                input.select_all(window, cx);
            }
        });
        cx.notify();
        true
    }

    // Returns how many bytes the form region reads from its file by default. This is the region
    // length, or the file bytes past the offset when that is less.
    fn file_fill(&self, form: &Form, cx: &App) -> Option<u64> {
        if form.page == Page::Split || form.backing != Kind::File {
            return None;
        }
        let length = parse_hex(&form.fields[3].read(cx).value())?;
        let offset = parse_hex(&form.fields[4].read(cx).value())?;
        let row = form.file.read(cx).selected_index(cx).map_or(0, |i| i.row);
        let file = self.files.get(row)?.length?;
        Some(length.min(file.saturating_sub(offset)))
    }

    // Fills in the bytes read from the file, unless the user wrote their own value.
    fn refill(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = &self.form else {
            return;
        };
        let Some(fill) = self.file_fill(form, cx) else {
            return;
        };
        let field = form.fields[5].clone();
        let current = parse_hex(&field.read(cx).value());
        if form.auto.is_none() || current != form.auto || current == Some(fill) {
            return;
        }
        field.update(cx, |input, cx| {
            input.set_value(format!("{fill:x}"), window, cx)
        });
        if let Some(form) = &mut self.form {
            form.auto = Some(fill);
        }
        cx.notify();
    }

    // Returns the backing kinds the host offers, in tab order.
    fn kinds(&self) -> Vec<Kind> {
        let mut kinds = vec![Kind::File, Kind::Zero];
        if self.options.mmio {
            kinds.push(Kind::Mmio);
        }
        if self.options.spaces {
            kinds.push(Kind::Unavailable);
        }
        kinds
    }

    fn file_name(&self, id: &Option<String>) -> String {
        self.files.iter().find(|file| &file.id == id).map_or_else(
            || match id {
                Some(id) => format!("Missing file {}", short_id(id)),
                None => "Original file".into(),
            },
            |file| file.name.clone(),
        )
    }

    /// Returns the source files the regions can come from.
    pub fn files(&self) -> &[FileChoice] {
        &self.files
    }

    /// Returns the regions the editor shows.
    pub fn layout(&self) -> &Arc<Layout> {
        &self.layout
    }

    /// Returns `true` while the region form is open.
    pub fn editing(&self) -> bool {
        self.form.is_some()
    }

    /// Replaces the regions shown and keeps the selected region if it still exists.
    ///
    /// After a commit, the selection saved for the committed edit is restored instead.
    pub fn set_layout(&mut self, layout: Layout, cx: &mut Context<Self>) {
        let keep = self.pending.take().or_else(|| {
            self.selected
                .and_then(|i| self.layout.blocks.get(i))
                .map(|b| (b.space.clone(), b.start))
        });
        self.overview = Overview::new(&layout);
        self.layout = Arc::new(layout);
        self.map_hover = None;
        self.selected = keep
            .and_then(|(space, start)| {
                self.layout.blocks.iter().position(|b| {
                    b.space == space && b.start <= start && b.end().is_some_and(|end| start < end)
                })
            })
            .or((!self.layout.blocks.is_empty()).then_some(0));
        self.reveal_selection = true;
        cx.notify();
    }

    /// Updates the host state.
    ///
    /// While the project is not ready or is busy, every change is disabled.
    pub fn set_state(&mut self, ready: bool, busy: bool, cx: &mut Context<Self>) {
        if self.ready != ready || self.busy != busy {
            self.ready = ready;
            self.busy = busy;
            cx.notify();
        }
    }

    /// Applies the host result for a commit.
    ///
    /// Success closes the open page. An error is shown on the page.
    pub fn finished(
        &mut self,
        result: Result<(), String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(()) => {
                self.form = None;
                self.error = None;
                window.focus(&self.focus, cx);
            }
            Err(error) => {
                self.pending = None;
                self.error = Some(error);
            }
        }
        cx.notify();
    }

    /// Shows `error` below the form, or clears it.
    pub fn show_error(&mut self, error: Option<String>, cx: &mut Context<Self>) {
        self.error = error;
        cx.notify();
    }

    /// Closes the form without committing it.
    pub fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.form.take().is_none() {
            return;
        }
        self.error = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Selects the region containing `address` and opens its edit page if `edit` is true.
    pub fn reveal(
        &mut self,
        space: &str,
        address: u64,
        edit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.form.is_some() {
            return;
        }
        if let Some(index) = self.layout.blocks.iter().position(|b| {
            b.space == space && b.start <= address && b.end().is_some_and(|end| address < end)
        }) {
            self.select(index, cx);
            if edit && self.ready {
                self.open(Page::Edit, window, cx);
            }
        }
    }

    fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.busy || self.form.is_some() {
            return;
        }
        self.selected = Some(index);
        self.reveal_selection = true;
        self.error = None;
        cx.notify();
    }

    fn open(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        let index = if page == Page::Create {
            None
        } else {
            self.selected
        };
        let block = index
            .and_then(|i| self.layout.blocks.get(i))
            .cloned()
            .unwrap_or_else(|| Block {
                name: "New region".into(),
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
        let (backing, offset, initialized, file) = match &block.backing {
            Backing::File {
                source,
                offset,
                initialized,
            } => (Kind::File, *offset, *initialized, source.clone()),
            Backing::Zero => (Kind::Zero, 0, 0, None),
            Backing::Mmio => (Kind::Mmio, 0, 0, None),
            Backing::Unavailable => (Kind::Unavailable, 0, 0, None),
        };
        let row = self.files.iter().position(|f| f.id == file).unwrap_or(0);
        let file = file_picker(&self.files, row, window, cx);
        let watch = watch_file(&file, window, cx);
        let values = if page == Page::Split {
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
        let split = page == Page::Split;
        let subscriptions = fields
            .iter()
            .enumerate()
            .map(|(index, field)| {
                cx.subscribe_in(
                    field,
                    window,
                    move |this, _, event: &InputEvent, window, cx| {
                        match event {
                            InputEvent::PressEnter { .. } => this.save(cx),
                            // Length and offset determine the bytes read from the file.
                            InputEvent::Change if !split && (index == 3 || index == 4) => {
                                this.refill(window, cx)
                            }
                            _ => {}
                        }
                    },
                )
            })
            .collect();
        fields[0].update(cx, |input, cx| input.focus(window, cx));
        let mut form = Form {
            page,
            index,
            fields,
            permissions: [block.readable, block.writable, block.executable],
            backing,
            file,
            _file: watch,
            auto: None,
            _subscriptions: subscriptions,
        };

        // A region that is not file-backed, or that reads all the bytes it can, follows its
        // length and offset. A region that reads fewer bytes keeps its value.
        form.auto = if backing != Kind::File {
            Some(initialized)
        } else {
            self.file_fill(&form, cx)
                .filter(|fill| *fill == initialized)
        };
        self.form = Some(form);
        self.error = None;
        cx.notify();
    }

    fn propose(
        &mut self,
        layout: Layout,
        selection: Option<(String, u64)>,
        cx: &mut Context<Self>,
    ) {
        if self.busy || !self.ready {
            return;
        }
        if let Err(error) = layout.validate(&self.primary) {
            self.error = Some(error);
            cx.notify();
            return;
        }
        self.pending = selection;
        self.error = None;
        cx.emit(RegionEvent::Commit(layout));
        cx.notify();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(form) = &self.form else {
            return;
        };
        let text = |i: usize| form.fields[i].read(cx).value().trim().to_owned();
        let hex = |i: usize, what: &str| {
            let text = text(i);
            u64::from_str_radix(text.strip_prefix("0x").unwrap_or(&text), 16)
                .map_err(|_| format!("Enter the {what} in hexadecimal"))
        };
        let result = (|| -> Result<(Layout, (String, u64)), String> {
            let mut layout = (*self.layout).clone();

            if form.page == Page::Split {
                let index = form.index.ok_or("Select a region to split")?;
                let at = hex(0, "split address")?;
                let (left, right) = layout.blocks[index].split(at)?;
                let selection = (left.space.clone(), left.start);
                layout.blocks.splice(index..=index, [left, right]);
                return Ok((layout, selection));
            }
            let mut block = match form.index {
                Some(index) => layout.blocks[index].clone(),
                None => Block {
                    name: String::new(),
                    space: self.primary.clone(),
                    start: 0,
                    length: 0,
                    readable: true,
                    writable: false,
                    executable: false,
                    backing: Backing::Zero,
                },
            };
            block.name = text(0);
            [block.readable, block.writable, block.executable] = form.permissions;

            if self.options.structure {
                if self.options.spaces {
                    block.space = text(1);
                }
                block.start = hex(2, "start address")?;
                block.length = hex(3, "length")?;
                block.backing = match form.backing {
                    Kind::File => Backing::File {
                        source: form
                            .file
                            .read(cx)
                            .selected_index(cx)
                            .and_then(|i| self.files.get(i.row))
                            .and_then(|file| file.id.clone()),
                        offset: hex(4, "file offset")?,
                        initialized: hex(5, "initialized length")?,
                    },
                    Kind::Zero => Backing::Zero,
                    Kind::Mmio => Backing::Mmio,
                    Kind::Unavailable => Backing::Unavailable,
                };
            }
            let selection = (block.space.clone(), block.start);

            match form.index {
                Some(index) => layout.blocks[index] = block,
                None => layout.blocks.push(block),
            }
            layout.sort();
            Ok((layout, selection))
        })();

        match result {
            Ok((layout, selection)) => self.propose(layout, Some(selection), cx),
            Err(error) => {
                self.error = Some(error);
                cx.notify();
            }
        }
    }

    fn mergeable(&self) -> Option<Block> {
        let index = self.selected?;
        let next = self.layout.blocks.get(index + 1)?;
        self.layout.blocks[index].merge(next).ok()
    }

    fn merge(&mut self, cx: &mut Context<Self>) {
        let (Some(index), Some(merged)) = (self.selected, self.mergeable()) else {
            return;
        };
        let mut layout = (*self.layout).clone();
        let selection = (merged.space.clone(), merged.start);
        layout.blocks.splice(index..=index + 1, [merged]);
        self.propose(layout, Some(selection), cx);
    }

    fn remove(&mut self, cx: &mut Context<Self>) {
        let Some(index) = self.selected else {
            return;
        };
        let mut layout = (*self.layout).clone();
        let removed = layout.blocks.remove(index);
        self.propose(layout, Some((removed.space, removed.start)), cx);
    }

    //
    // MARK: Render
    //
    fn render_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let weak = cx.entity().downgrade();
        let layout = self.layout.clone();
        let labels = self.overview.labels.clone();
        let selected = self.selected;
        let locked = self.busy || self.form.is_some();
        let spaces = layout
            .blocks
            .iter()
            .any(|block| block.space != self.primary);
        let list = uniform_list(
            "memory-region-list",
            layout.blocks.len(),
            move |range, _, cx| {
                range
                    .map(|i| {
                        let block = &layout.blocks[i];
                        let weak = weak.clone();
                        let end = block.end().unwrap_or(block.start);
                        let span = if spaces {
                            format!("{}:{:x}–{:x}", block.space, block.start, end)
                        } else {
                            format!("{:x}–{:x}", block.start, end)
                        };
                        div().h(px(44.)).px_2().child(
                            Button::new(("memory-region", i))
                                .ghost()
                                .disabled(locked && selected != Some(i))
                                .selected(selected == Some(i))
                                .when(selected == Some(i), |button| {
                                    button.bg(cx.theme().selection)
                                })
                                .w_full()
                                .h(px(40.))
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap_0p5()
                                        .w_full()
                                        .text_left()
                                        .overflow_hidden()
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_2()
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .text_sm()
                                                        .text_ellipsis()
                                                        .child(labels[i].clone()),
                                                )
                                                .child(permission_letters(block, cx)),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_family(cx.theme().mono_font_family.clone())
                                                .text_color(cx.theme().muted_foreground)
                                                .text_ellipsis()
                                                .child(span),
                                        ),
                                )
                                .on_click(move |_, _, cx| {
                                    let _ = weak.update(cx, |this, cx| this.select(i, cx));
                                }),
                        )
                    })
                    .collect::<Vec<_>>()
            },
        )
        .track_scroll(&self.scroll)
        .size_full();
        div()
            .w(relative(0.34))
            .min_w(px(180.))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .border_r_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .h(px(40.))
                    .px_3()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(match self.layout.blocks.len() {
                                1 => "1 region".to_owned(),
                                n => format!("{n} regions"),
                            }),
                    )
                    .when(self.options.structure, |header| {
                        header.child(
                            Button::new("new-memory-region")
                                .small()
                                .ghost()
                                .icon(IconName::Plus)
                                .label("New region")
                                .disabled(!self.ready || self.busy || self.form.is_some())
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open(Page::Create, window, cx)
                                })),
                        )
                    }),
            )
            .child(div().flex_1().min_h_0().child(list))
    }

    fn render_detail(&self, block: &Block, cx: &mut Context<Self>) -> Div {
        let enabled = self.ready && !self.busy;
        let label = self
            .selected
            .and_then(|i| self.overview.labels.get(i))
            .cloned()
            .unwrap_or_else(|| block.name.clone());
        let end = block.end().unwrap_or(block.start);
        let mut actions = div()
            .flex()
            .flex_wrap()
            .gap_2()
            .child(
                Button::new("edit-memory-region")
                    .small()
                    .label("Edit")
                    .disabled(!enabled)
                    .on_click(cx.listener(|this, _, window, cx| this.open(Page::Edit, window, cx))),
            )
            .child(
                Button::new("split-memory-region")
                    .small()
                    .label("Split")
                    .disabled(!enabled || block.length < 2)
                    .on_click(
                        cx.listener(|this, _, window, cx| this.open(Page::Split, window, cx)),
                    ),
            )
            .child(
                Button::new("merge-memory-region")
                    .small()
                    .label("Merge with next")
                    .disabled(!enabled || self.mergeable().is_none())
                    .on_click(cx.listener(|this, _, _, cx| this.merge(cx))),
            );
        if self.options.structure {
            actions = actions.child(
                Button::new("remove-memory-region")
                    .small()
                    .label("Remove")
                    .disabled(!enabled || self.layout.blocks.len() < 2)
                    .on_click(cx.listener(|this, _, _, cx| this.remove(cx))),
            );
        }
        let mut detail = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_lg()
                            .font_family(cx.theme().mono_font_family.clone())
                            .child(label),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .when(self.options.spaces, |text| {
                                text.child(if block.space == self.primary {
                                    format!("Address space: {}", block.space)
                                } else {
                                    format!("Overlay space: {} (not analyzed)", block.space)
                                })
                            }),
                    ),
            )
            .child(actions)
            .child(divider(cx))
            .child(property("Start", format!("0x{:x}", block.start), true, cx))
            .child(property("End", format!("0x{end:x}"), true, cx))
            .child(property("Size", size_text(block.length), false, cx))
            .child(
                div()
                    .flex()
                    .gap_3()
                    .items_center()
                    .child(property_label("Permissions", cx))
                    .child(permission_chips(
                        [block.readable, block.writable, block.executable],
                        None::<fn(&usize, &mut Window, &mut App)>,
                        cx,
                    )),
            );
        if !self.options.structure {
            return detail;
        }
        detail = detail.child(divider(cx));

        match block.backing {
            Backing::File {
                ref source,
                offset,
                initialized,
            } => {
                detail = detail
                    .child(property("Backing", self.file_name(source), false, cx))
                    .child(property("File offset", format!("0x{offset:x}"), true, cx));
                if initialized < block.length {
                    detail = detail
                        .child(property("From file", size_text(initialized), false, cx))
                        .child(property(
                            "Zero-filled",
                            size_text(block.length - initialized),
                            false,
                            cx,
                        ));
                }
            }
            Backing::Zero => {
                detail = detail.child(property("Backing", "Zero-filled".into(), false, cx))
            }
            Backing::Mmio => {
                detail = detail.child(property("Backing", "MMIO registers".into(), false, cx))
            }
            Backing::Unavailable => {
                detail = detail.child(property("Backing", "No bytes available".into(), false, cx))
            }
        }
        detail
    }

    fn render_form(&self, form: &Form, cx: &mut Context<Self>) -> Div {
        let name = form
            .index
            .and_then(|i| self.overview.labels.get(i))
            .cloned()
            .unwrap_or_default();
        let (title, action) = match form.page {
            Page::Edit => (format!("Edit region: {name}"), "Save region"),
            Page::Create => ("New region".to_owned(), "Create region"),
            Page::Split => (format!("Split region: {name}"), "Split region"),
        };
        let field = |label: &str, index: usize, cx: &mut Context<Self>| {
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(property_label(label, cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(Input::new(&form.fields[index]).disabled(self.busy)),
                )
        };
        let mut body = div().flex().flex_col().gap_3();

        if form.page == Page::Split {
            body = body.child(field("Split at (hex)", 0, cx)).child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("Both parts keep these permissions. Merge them to undo."),
            );
        } else {
            body = body.child(field("Name", 0, cx));

            if self.options.structure {
                if self.options.spaces {
                    body = body.child(field("Address space", 1, cx));
                }
                body = body
                    .child(field("Start (hex)", 2, cx))
                    .child(field("Length (hex)", 3, cx));
            }
            body = body.child(
                div()
                    .flex()
                    .gap_3()
                    .items_center()
                    .child(property_label("Permissions", cx))
                    .child(permission_chips(
                        form.permissions,
                        Some(cx.listener(|this, index: &usize, _, cx| {
                            if let Some(form) = &mut this.form {
                                form.permissions[*index] = !form.permissions[*index];
                                cx.notify();
                            }
                        })),
                        cx,
                    )),
            );

            if self.options.structure {
                let kinds = self.kinds();
                let offered = kinds.clone();
                body = body.child(
                    div()
                        .flex()
                        .gap_3()
                        .items_center()
                        .child(property_label("Backing", cx))
                        .child(
                            TabBar::new("memory-backing")
                                .small()
                                .segmented()
                                .selected_index(
                                    kinds
                                        .iter()
                                        .position(|kind| *kind == form.backing)
                                        .unwrap_or(0),
                                )
                                .children(kinds.iter().map(|kind| Tab::new().label(kind.label())))
                                .on_click(cx.listener(move |this, index: &usize, window, cx| {
                                    if let Some(form) = &mut this.form {
                                        form.backing = offered[*index];
                                        this.refill(window, cx);
                                        cx.notify();
                                    }
                                })),
                        ),
                );

                if form.backing == Kind::File {
                    body = body
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_3()
                                .child(property_label("File", cx))
                                .child(
                                    div().flex_1().min_w_0().child(
                                        Select::new(&form.file)
                                            .small()
                                            .accessibility_label("File")
                                            .disabled(self.busy)
                                            .w_full(),
                                    ),
                                )
                                .child(
                                    Button::new("memory-region-add-file")
                                        .small()
                                        .ghost()
                                        .icon(IconName::Plus)
                                        .label("Add file…")
                                        .tooltip("Embed another file in the project to read regions from")
                                        .disabled(self.busy || !self.ready)
                                        .on_click(cx.listener(|_, _, _, cx| {
                                            cx.emit(RegionEvent::AddFile)
                                        })),
                                ),
                        )
                        .child(field("File offset (hex)", 4, cx))
                        .child(field("From file (hex)", 5, cx))
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child("Bytes past the file length read as zero."),
                        );
                }
                if form.backing == Kind::Mmio {
                    body = body.child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(
                                "Memory-mapped registers. The decompiler keeps every read \
                                 and write of them.",
                            ),
                    );
                }
            }
        }
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        Button::new("memory-region-back")
                            .small()
                            .ghost()
                            .icon(IconName::ChevronLeft)
                            .tooltip("Back without saving (Esc)")
                            .disabled(self.busy)
                            .on_click(cx.listener(|this, _, window, cx| this.cancel(window, cx))),
                    )
                    .child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    ),
            )
            .child(body)
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("memory-region-cancel")
                            .ghost()
                            .label("Cancel")
                            .disabled(self.busy)
                            .on_click(cx.listener(|this, _, window, cx| this.cancel(window, cx))),
                    )
                    .child(
                        Button::new("memory-region-save")
                            .primary()
                            .label(if self.busy { "Saving…" } else { action })
                            .disabled(self.busy || !self.ready)
                            .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
                    ),
            )
    }
}

impl Render for RegionEditor {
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
        let selected = self
            .selected
            .and_then(|i| self.layout.blocks.get(i))
            .cloned();
        let content = match (&self.form, &selected) {
            (Some(form), _) => self.render_form(form, cx),
            (None, Some(block)) => self.render_detail(block, cx),
            (None, None) => div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child("Select a region."),
        };
        div()
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .min_h_0()
            .child(self.render_map(cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(self.render_list(cx))
                    .child(
                        div()
                            .id("memory-region-detail")
                            .flex_1()
                            .min_w_0()
                            .p_4()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .overflow_y_scroll()
                            .child(content)
                            .children(self.error.clone().map(|error| {
                                div()
                                    .flex()
                                    .gap_2()
                                    .items_start()
                                    .text_sm()
                                    .text_color(cx.theme().danger)
                                    .child(Icon::new(IconName::TriangleAlert).size_4().mt_0p5())
                                    .child(div().flex_1().child(error))
                            })),
                    ),
            )
    }
}

//
// MARK: Helpers
//

fn size_text(bytes: u64) -> String {
    match bytes {
        1 => "1 byte".into(),
        n if n >= 1 << 20 && n.is_multiple_of(1 << 20) => {
            format!("{} MiB (0x{n:x} bytes)", n >> 20)
        }
        n if n >= 1 << 10 && n.is_multiple_of(1 << 10) => {
            format!("{} KiB (0x{n:x} bytes)", n >> 10)
        }
        n => format!("{n} bytes (0x{n:x})"),
    }
}

fn divider(cx: &App) -> Div {
    div().h_px().bg(cx.theme().border)
}

fn property_label(label: &str, cx: &App) -> Div {
    div()
        .w(px(110.))
        .flex_shrink_0()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(label.to_owned())
}

fn property(label: &str, value: String, monospace: bool, cx: &App) -> Div {
    div()
        .flex()
        .gap_3()
        .items_center()
        .child(property_label(label, cx))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_sm()
                .when(monospace, |value| {
                    value.font_family(cx.theme().mono_font_family.clone())
                })
                .child(value),
        )
}

// Returns compact `rwx` letters for list rows, colored like the overview.
fn permission_letters(block: &Block, cx: &App) -> Div {
    let colors = permission_colors(cx);
    div()
        .flex()
        .flex_shrink_0()
        .font_family(cx.theme().mono_font_family.clone())
        .text_xs()
        .children(
            [block.readable, block.writable, block.executable]
                .into_iter()
                .zip(['r', 'w', 'x'])
                .zip(colors)
                .map(|((on, letter), color)| {
                    div()
                        .text_color(if on {
                            color
                        } else {
                            cx.theme().muted_foreground.opacity(0.5)
                        })
                        .child(if on { letter.to_string() } else { "-".into() })
                }),
        )
}

type Toggle = Box<dyn Fn(&usize, &mut Window, &mut App)>;

// Returns Read, Write and Execute chips. A chip is filled in its overview color when on and
// outlined when off. The chips are clickable only when `toggle` is given.
fn permission_chips(
    flags: [bool; 3],
    toggle: Option<impl Fn(&usize, &mut Window, &mut App) + 'static>,
    cx: &App,
) -> Div {
    let toggle: Option<std::rc::Rc<Toggle>> =
        toggle.map(|toggle| std::rc::Rc::new(Box::new(toggle) as Toggle));
    let colors = permission_colors(cx);
    div().flex().gap_2().children((0..3).map(|index| {
        let on = flags[index];
        let color = colors[index];
        let chip = div()
            .id(("memory-permission", index))
            .h(px(24.))
            .px_2()
            .flex()
            .items_center()
            .gap_1()
            .rounded(cx.theme().radius)
            .border_1()
            .text_xs()
            .when(on, |chip| {
                chip.bg(color.opacity(0.16))
                    .border_color(color.opacity(0.55))
                    .text_color(cx.theme().foreground)
            })
            .when(!on, |chip| {
                chip.border_color(cx.theme().border)
                    .text_color(cx.theme().muted_foreground)
            })
            .child(
                Icon::new(if on { IconName::Check } else { IconName::Minus })
                    .size_3()
                    .text_color(if on {
                        color
                    } else {
                        cx.theme().muted_foreground
                    }),
            )
            .child(PERMISSIONS[index]);
        match &toggle {
            Some(toggle) => {
                let toggle = toggle.clone();
                chip.cursor_pointer()
                    .hover(|chip| chip.border_color(color.opacity(0.8)))
                    .on_click(move |_, window, cx| toggle(&index, window, cx))
                    .into_any_element()
            }
            None => chip.into_any_element(),
        }
    }))
}

fn file_picker(
    files: &[FileChoice],
    row: usize,
    window: &mut Window,
    cx: &mut App,
) -> Entity<SelectState<SearchableVec<String>>> {
    let names: Vec<String> = files.iter().map(|file| file.name.clone()).collect();
    cx.new(|cx| {
        SelectState::new(
            SearchableVec::new(names),
            Some(IndexPath::new(row)),
            window,
            cx,
        )
    })
}

// Refills the bytes read from the file when another file is chosen.
fn watch_file(
    file: &Entity<SelectState<SearchableVec<String>>>,
    window: &mut Window,
    cx: &mut Context<RegionEditor>,
) -> Subscription {
    cx.subscribe_in(
        file,
        window,
        |this, _, event: &SelectEvent<SearchableVec<String>>, window, cx| {
            if matches!(event, SelectEvent::Confirm(_)) {
                this.refill(window, cx);
            }
        },
    )
}

fn parse_hex(text: &str) -> Option<u64> {
    let text = text.trim();
    u64::from_str_radix(text.strip_prefix("0x").unwrap_or(text), 16).ok()
}

// Returns the start of a content identity, which is enough to tell files apart.
fn short_id(id: &str) -> &str {
    let hash = id.strip_prefix("sha256:").unwrap_or(id);
    &hash[..hash.len().min(12)]
}
