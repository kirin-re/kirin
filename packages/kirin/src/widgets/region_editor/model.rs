//! State of the region editor: the layout shown, the selected region, the open page and the host's
//! answers.
//!
//! The host saves whatever [`RegionEditor::on_commit`] hands it and reports back with
//! [`RegionEditor::finished`].

use std::rc::Rc;
use std::sync::Arc;

use crate::state::reactive::Shared;
use kirin_app::memory::layout::{Backing, Block, Layout};
use kirin_app::memory::overview::Overview;
use zgui::prelude::*;

use super::form::{BackingKind, Field, Form, Page};

/// Changes that a host lets users make.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    /// Create and remove regions, and change addresses and backing.
    pub structure: bool,
    /// If true, offers overlay address spaces and unavailable backing.
    ///
    /// A raw import lays out one address space from its file and zero-filled memory.
    pub spaces: bool,
    /// If true, offers memory-mapped I/O backing.
    ///
    /// Only a raw image hands its memory to the decompiler, which is what this backing changes.
    pub mmio: bool,
}

impl Options {
    /// Returns the backing kinds a page offers, in order.
    pub fn backings(self) -> Vec<BackingKind> {
        let mut kinds = vec![BackingKind::File, BackingKind::Zero];
        if self.mmio {
            kinds.push(BackingKind::Mmio);
        }
        if self.spaces {
            kinds.push(BackingKind::Unavailable);
        }
        kinds
    }
}

/// A file regions can read. The first is the program's own file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileChoice {
    /// Content identity of the file, or `None` for the file of the program itself.
    pub id: Option<String>,
    pub name: String,
    /// Its length in bytes, when known: a region reading it takes as many of its bytes as fit
    /// by default.
    pub length: Option<u64>,
}

type Commit = Rc<dyn Fn(Layout)>;
type AddFile = Rc<dyn Fn()>;

/// The editor's state. It is cheap to copy. Create it under the owner that shows it.
#[derive(Copy, Clone)]
pub struct RegionEditor {
    pub(super) options: Options,
    pub(super) primary: StoredValue<String, LocalStorage>,
    pub(super) layout: RwSignal<Shared<Layout>, LocalStorage>,
    pub(super) overview: Memo<Shared<Overview>>,
    pub(super) hover: RwSignal<Option<usize>, LocalStorage>,
    pub(super) selected: RwSignal<Option<usize>, LocalStorage>,
    /// Bumped to scroll the list to the selected region.
    pub(super) reveal: RwSignal<u64, LocalStorage>,
    pub(super) form: Form,
    /// Selection to restore once the host publishes a committed layout.
    pending: StoredValue<Option<(String, u64)>, LocalStorage>,
    /// Files that regions can read. The list is never empty.
    pub(super) files: RwSignal<Vec<FileChoice>, LocalStorage>,
    pub(super) busy: RwSignal<bool, LocalStorage>,
    pub(super) ready: RwSignal<bool, LocalStorage>,
    pub(super) error: RwSignal<Option<String>, LocalStorage>,
    commit: StoredValue<Option<Commit>, LocalStorage>,
    add_file: StoredValue<Option<AddFile>, LocalStorage>,
}

/// Returns the region of `space` that holds `address`.
fn containing(layout: &Layout, space: &str, address: u64) -> Option<usize> {
    layout.blocks.iter().position(|b| {
        b.space == space && b.start <= address && b.end().is_some_and(|end| address < end)
    })
}

impl RegionEditor {
    pub fn new(layout: Layout, primary: String, selected: Option<usize>, options: Options) -> Self {
        let first = (!layout.blocks.is_empty()).then_some(0);
        let layout = RwSignal::new_local(Shared::new(Arc::new(layout)));
        Self {
            options,
            primary: StoredValue::new_local(primary),
            overview: Memo::new(move |_| {
                Shared::new(Arc::new(layout.with(|layout| Overview::new(layout))))
            }),
            layout,
            hover: RwSignal::new_local(None),
            selected: RwSignal::new_local(selected.or(first)),
            reveal: RwSignal::new_local(0),
            form: Form::new(),
            pending: StoredValue::new_local(None),
            files: RwSignal::new_local(vec![FileChoice {
                id: None,
                name: "Original file".into(),
                length: None,
            }]),
            busy: RwSignal::new_local(false),
            ready: RwSignal::new_local(true),
            error: RwSignal::new_local(None),
            commit: StoredValue::new_local(None),
            add_file: StoredValue::new_local(None),
        }
    }

    /// Sets what the host does with a layout that the user saved.
    ///
    /// The host persists it, then calls [`finished`](Self::finished) and
    /// [`set_layout`](Self::set_layout) with the layout it holds.
    pub fn on_commit(self, commit: impl Fn(Layout) + 'static) {
        self.commit.set_value(Some(Rc::new(commit)));
    }

    /// Sets what the host does when the user asks to add a file that regions can read.
    ///
    /// The host chooses and embeds a file, then calls [`set_files`](Self::set_files) with it
    /// selected.
    pub fn on_add_file(self, add: impl Fn() + 'static) {
        self.add_file.set_value(Some(Rc::new(add)));
    }

    pub(super) fn ask_for_file(self) {
        if let Some(add) = self.add_file.get_value() {
            add();
        }
    }

    pub fn primary(self) -> String {
        self.primary.get_value()
    }

    /// Returns the layout of the regions shown.
    pub fn layout(self) -> Arc<Layout> {
        self.layout.get().0
    }

    pub fn layout_untracked(self) -> Arc<Layout> {
        self.layout.get_untracked().0
    }

    /// Returns the files that regions can read. The program's own file comes first.
    pub fn files(self) -> Vec<FileChoice> {
        self.files.get_untracked()
    }

    /// Returns true while an edit, create or split page is open.
    pub fn editing(self) -> bool {
        self.form.page.get().is_some()
    }

    pub fn editing_untracked(self) -> bool {
        self.form.page.get_untracked().is_some()
    }

    /// Replaces the files that regions can read. The program's own file must come first.
    ///
    /// An open page keeps its choice of file, unless `select` names a file, in which case it
    /// switches to that one.
    pub fn set_files(self, files: Vec<FileChoice>, select: Option<String>) {
        if files.is_empty() {
            return;
        }
        let current = self
            .files
            .with_untracked(|f| f.get(self.form.file.get_untracked()).map(|f| f.id.clone()));
        let open = self.editing_untracked();
        if open && select.is_some() {
            self.form.backing.set(BackingKind::File);
        }
        let wanted = select.map(Some).or(current).unwrap_or(None);
        let row = files.iter().position(|f| f.id == wanted).unwrap_or(0);
        self.files.set(files);
        self.form.file.set(row);
        self.refill();
    }

    /// Opens the selected region's page with its start address selected, so typing places it.
    pub fn edit_start(self) {
        if self.busy.get_untracked()
            || !self.ready.get_untracked()
            || self.editing_untracked()
            || self.selected.get_untracked().is_none()
        {
            return;
        }
        self.open(Page::Edit);
        self.form.focus.set(Some(Field::Start));
    }

    /// Writes `start` into the start field of the open region page and selects it.
    ///
    /// Writes only while the field still holds the start of the region, unless `force` is true.
    /// Returns true if it wrote the value.
    pub fn propose_start(self, start: u64, force: bool) -> bool {
        if self.form.page.get_untracked() != Some(Page::Edit) {
            return false;
        }
        let Some(block) = self.form_block() else {
            return false;
        };
        if !force
            && kirin_app::text::parse_hex(&self.form.start.get_untracked()) != Some(block.start)
        {
            return false;
        }
        self.form.start.set(format!("{start:x}"));
        self.form.reselect.update(|n| *n += 1);
        true
    }

    fn form_block(self) -> Option<Block> {
        let index = self.form.index.get_untracked()?;
        self.layout.with_untracked(|l| l.blocks.get(index).cloned())
    }

    /// Returns the byte count that the region of the open page reads from its file by default.
    ///
    /// The count is the length of the region, or what the file holds past the offset when that
    /// is less.
    fn file_fill(self) -> Option<u64> {
        if self.form.page.get_untracked() == Some(Page::Split)
            || self.form.backing.get_untracked() != BackingKind::File
        {
            return None;
        }
        let length = kirin_app::text::parse_hex(&self.form.length.get_untracked())?;
        let offset = kirin_app::text::parse_hex(&self.form.offset.get_untracked())?;
        let row = self.form.file.get_untracked();
        let file = self.files.with_untracked(|f| f.get(row)?.length)?;
        Some(fill(length, offset, file))
    }

    /// Fills in the number of bytes read from the file, unless the user has typed a value.
    pub(super) fn refill(self) {
        if !self.editing_untracked() {
            return;
        }
        let Some(fill) = self.file_fill() else {
            return;
        };
        let current = kirin_app::text::parse_hex(&self.form.initialized.get_untracked());
        let auto = self.form.auto.get_value();
        if auto.is_none() || current != auto || current == Some(fill) {
            return;
        }
        self.form.initialized.set(format!("{fill:x}"));
        self.form.auto.set_value(Some(fill));
    }

    /// Returns the name shown for the file with identity `id`.
    pub(super) fn file_name(self, id: &Option<String>) -> String {
        self.files.with(|files| {
            files.iter().find(|file| &file.id == id).map_or_else(
                || match id {
                    Some(id) => format!("Missing file {}", kirin_app::text::short_id(id)),
                    None => "Original file".into(),
                },
                |file| file.name.clone(),
            )
        })
    }

    /// Replaces the regions shown, keeping the selected region where it exists.
    pub fn set_layout(self, layout: Layout) {
        let keep = self
            .pending
            .try_update_value(Option::take)
            .flatten()
            .or_else(|| {
                let selected = self.selected.get_untracked()?;
                self.layout
                    .with_untracked(|l| l.blocks.get(selected).map(|b| (b.space.clone(), b.start)))
            });
        let selected = keep
            .and_then(|(space, start)| containing(&layout, &space, start))
            .or((!layout.blocks.is_empty()).then_some(0));
        self.layout.set(Shared::new(Arc::new(layout)));
        self.hover.set(None);
        self.selected.set(selected);
        self.reveal.update(|n| *n += 1);
    }

    /// Sets whether the host can accept changes. A closed or busy project disables every change.
    pub fn set_state(self, ready: bool, busy: bool) {
        if self.ready.get_untracked() != ready {
            self.ready.set(ready);
        }
        if self.busy.get_untracked() != busy {
            self.busy.set(busy);
        }
    }

    /// Reports the result of a commit. On success, the open page closes.
    pub fn finished(self, result: Result<(), String>) {
        match result {
            Ok(()) => {
                self.form.page.set(None);
                self.error.set(None);
            }
            Err(error) => {
                self.pending.set_value(None);
                self.error.set(Some(error));
            }
        }
    }

    pub fn show_error(self, error: Option<String>) {
        self.error.set(error);
    }

    /// Closes the open page without saving. Answers whether one was open.
    pub fn cancel(self) -> bool {
        if self.busy.get_untracked() || !self.editing_untracked() {
            return false;
        }
        self.form.page.set(None);
        self.error.set(None);
        true
    }

    /// Selects the region containing `address`, optionally opening its edit page.
    pub fn reveal(self, space: &str, address: u64, edit: bool) {
        if self.busy.get_untracked() || self.editing_untracked() {
            return;
        }
        let Some(index) = self
            .layout
            .with_untracked(|l| containing(l, space, address))
        else {
            return;
        };
        self.select(index);
        if edit && self.ready.get_untracked() {
            self.open(Page::Edit);
        }
    }

    pub(super) fn select(self, index: usize) {
        if self.busy.get_untracked() || self.editing_untracked() {
            return;
        }
        self.selected.set(Some(index));
        self.reveal.update(|n| *n += 1);
        self.error.set(None);
    }

    pub(super) fn open(self, page: Page) {
        let index = if page == Page::Create {
            None
        } else {
            self.selected.get_untracked()
        };
        let primary = self.primary.get_value();
        let block = self.layout.with_untracked(|layout| {
            index
                .and_then(|i| layout.blocks.get(i))
                .cloned()
                .or_else(|| (page == Page::Create).then(|| new_block(layout, &primary)))
        });
        let Some(block) = block else {
            return;
        };
        let backing = BackingKind::of(&block.backing);
        let (offset, initialized, file) = match &block.backing {
            Backing::File {
                source,
                offset,
                initialized,
            } => (*offset, *initialized, source.clone()),
            Backing::Zero | Backing::Mmio | Backing::Unavailable => (0, 0, None),
        };
        let row = self
            .files
            .with_untracked(|f| f.iter().position(|f| f.id == file).unwrap_or(0));
        let form = self.form;
        form.index.set(index);
        form.split_at
            .set(format!("{:x}", block.start + block.length / 2));
        form.name.set(block.name.clone());
        form.space.set(block.space.clone());
        form.start.set(format!("{:x}", block.start));
        form.length.set(format!("{:x}", block.length));
        form.offset.set(format!("{offset:x}"));
        form.initialized.set(format!("{initialized:x}"));
        form.permissions
            .set([block.readable, block.writable, block.executable]);
        form.backing.set(backing);
        form.file.set(row);
        form.page.set(Some(page));
        form.focus.set(Some(if page == Page::Split {
            Field::SplitAt
        } else {
            Field::Name
        }));
        // A region not read from a file, or reading all it can, follows its length and offset;
        // one reading less keeps what it reads.
        form.auto.set_value(if backing != BackingKind::File {
            Some(initialized)
        } else {
            self.file_fill().filter(|fill| *fill == initialized)
        });
        self.error.set(None);
    }

    fn propose(self, layout: Layout, selection: Option<(String, u64)>) {
        if self.busy.get_untracked() || !self.ready.get_untracked() {
            return;
        }
        if let Err(error) = layout.validate(&self.primary.get_value()) {
            self.error.set(Some(error));
            return;
        }
        self.pending.set_value(selection);
        self.error.set(None);
        if let Some(commit) = self.commit.get_value() {
            commit(layout);
        }
    }

    /// Saves the open page.
    pub(super) fn save(self) {
        let Some(page) = self.form.page.get_untracked() else {
            return;
        };
        let layout = self.layout_untracked();
        let values = self.form.values(page);
        let source = self.files.with_untracked(|f| {
            f.get(self.form.file.get_untracked())
                .and_then(|f| f.id.clone())
        });
        let result = apply(
            &layout,
            &values,
            self.form.index.get_untracked(),
            source,
            self.options,
            &self.primary.get_value(),
        );
        match result {
            Ok((layout, selection)) => self.propose(layout, Some(selection)),
            Err(error) => self.error.set(Some(error)),
        }
    }

    /// Returns the selected region merged with the next one, if the two can be merged.
    pub(super) fn mergeable(self) -> Option<Block> {
        let index = self.selected.get()?;
        self.layout.with(|l| merged(l, index))
    }

    fn mergeable_untracked(self) -> Option<Block> {
        let index = self.selected.get_untracked()?;
        self.layout.with_untracked(|l| merged(l, index))
    }

    pub(super) fn merge(self) {
        let (Some(index), Some(merged)) =
            (self.selected.get_untracked(), self.mergeable_untracked())
        else {
            return;
        };
        let mut layout = (*self.layout_untracked()).clone();
        let selection = (merged.space.clone(), merged.start);
        layout.blocks.splice(index..=index + 1, [merged]);
        self.propose(layout, Some(selection));
    }

    pub(super) fn remove(self) {
        let Some(index) = self.selected.get_untracked() else {
            return;
        };
        let mut layout = (*self.layout_untracked()).clone();
        if index >= layout.blocks.len() {
            return;
        }
        let removed = layout.blocks.remove(index);
        self.propose(layout, Some((removed.space, removed.start)));
    }
}

/// Returns region `index` merged with the next region if they can merge.
fn merged(layout: &Layout, index: usize) -> Option<Block> {
    let next = layout.blocks.get(index + 1)?;
    layout.blocks.get(index)?.merge(next).ok()
}

/// Returns the byte count that a region reads from a file by default.
///
/// The count is `length`, or what the file holds past `offset` when that is less.
pub fn fill(length: u64, offset: u64, file: u64) -> u64 {
    length.min(file.saturating_sub(offset))
}

/// Creates a page of zeros after the last region of the primary space.
fn new_block(layout: &Layout, primary: &str) -> Block {
    Block {
        name: "New region".into(),
        space: primary.to_owned(),
        start: layout
            .blocks
            .iter()
            .filter(|b| b.space == primary)
            .filter_map(Block::end)
            .max()
            .unwrap_or(0),
        length: 0x1000,
        readable: true,
        writable: false,
        executable: false,
        backing: Backing::Zero,
    }
}

/// Values of a page as the user typed them.
#[derive(Clone, Debug, Default)]
pub struct Values {
    pub page: Option<Page>,
    pub split_at: String,
    pub name: String,
    pub space: String,
    pub start: String,
    pub length: String,
    pub offset: String,
    pub initialized: String,
    pub permissions: [bool; 3],
    pub backing: BackingKind,
}

/// Returns `layout` with the region split, edited or created, and the region to select after.
pub fn apply(
    layout: &Layout,
    values: &Values,
    index: Option<usize>,
    source: Option<String>,
    options: Options,
    primary: &str,
) -> Result<(Layout, (String, u64)), String> {
    let hex = |text: &str, what: &str| {
        kirin_app::text::parse_hex(text).ok_or_else(|| format!("Enter the {what} in hexadecimal"))
    };
    let mut layout = layout.clone();
    if values.page == Some(Page::Split) {
        let index = index.ok_or("Select a region to split")?;
        let at = hex(&values.split_at, "split address")?;
        let block = layout.blocks.get(index).ok_or("Select a region to split")?;
        let (left, right) = block.split(at)?;
        let selection = (left.space.clone(), left.start);
        layout.blocks.splice(index..=index, [left, right]);
        return Ok((layout, selection));
    }
    let mut block = match index.and_then(|i| layout.blocks.get(i)) {
        Some(block) => block.clone(),
        None => Block {
            name: String::new(),
            space: primary.to_owned(),
            start: 0,
            length: 0,
            readable: true,
            writable: false,
            executable: false,
            backing: Backing::Zero,
        },
    };
    block.name = values.name.trim().to_owned();
    [block.readable, block.writable, block.executable] = values.permissions;
    if options.structure {
        if options.spaces {
            block.space = values.space.trim().to_owned();
        }
        block.start = hex(&values.start, "start address")?;
        block.length = hex(&values.length, "length")?;
        block.backing = match values.backing {
            BackingKind::File => Backing::File {
                source,
                offset: hex(&values.offset, "file offset")?,
                initialized: hex(&values.initialized, "initialized length")?,
            },
            BackingKind::Zero => Backing::Zero,
            BackingKind::Mmio => Backing::Mmio,
            BackingKind::Unavailable => Backing::Unavailable,
        };
    }
    let selection = (block.space.clone(), block.start);
    match index.filter(|&i| i < layout.blocks.len()) {
        Some(index) => layout.blocks[index] = block,
        None => layout.blocks.push(block),
    }
    layout.sort();
    Ok((layout, selection))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(start: u64, length: u64) -> Layout {
        Layout {
            version: 1,
            blocks: vec![Block {
                name: "image".into(),
                space: "ram".into(),
                start,
                length,
                readable: true,
                writable: false,
                executable: true,
                backing: Backing::File {
                    source: None,
                    offset: 0,
                    initialized: length,
                },
            }],
        }
    }

    const RAW: Options = Options {
        structure: true,
        spaces: false,
        mmio: true,
    };

    fn edit(start: &str) -> Values {
        Values {
            page: Some(Page::Edit),
            name: "image".into(),
            space: "ignored".into(),
            start: start.into(),
            length: "100".into(),
            offset: "0".into(),
            initialized: "100".into(),
            permissions: [true, false, true],
            backing: BackingKind::File,
            ..Values::default()
        }
    }

    #[test]
    fn typing_a_start_moves_the_region() {
        let (layout, selection) =
            apply(&image(0, 0x100), &edit("2800"), Some(0), None, RAW, "ram").expect("valid");
        assert_eq!(layout.blocks[0].start, 0x2800);
        // Without address spaces, the region stays in the primary one.
        assert_eq!(layout.blocks[0].space, "ram");
        assert_eq!(selection, ("ram".into(), 0x2800));
    }

    #[test]
    fn hex_fields_say_which_is_wrong() {
        let error = apply(&image(0, 0x100), &edit("x"), Some(0), None, RAW, "ram").unwrap_err();
        assert_eq!(error, "Enter the start address in hexadecimal");
        let split = Values {
            page: Some(Page::Split),
            split_at: "nope".into(),
            ..Values::default()
        };
        let error = apply(&image(0, 0x100), &split, Some(0), None, RAW, "ram").unwrap_err();
        assert_eq!(error, "Enter the split address in hexadecimal");
        let error = apply(&image(0, 0x100), &split, None, None, RAW, "ram").unwrap_err();
        assert_eq!(error, "Select a region to split");
    }

    #[test]
    fn splitting_keeps_both_halves() {
        let split = Values {
            page: Some(Page::Split),
            split_at: "1080".into(),
            ..Values::default()
        };
        let (layout, selection) =
            apply(&image(0x1000, 0x100), &split, Some(0), None, RAW, "ram").expect("splits");
        assert_eq!(layout.blocks.len(), 2);
        assert_eq!(layout.blocks[1].start, 0x1080);
        assert_eq!(selection.1, 0x1000);
    }

    #[test]
    fn a_region_reads_what_the_file_holds() {
        assert_eq!(fill(0x100, 0, 0x80), 0x80);
        assert_eq!(fill(0x100, 0x40, 0x1000), 0x100);
        assert_eq!(fill(0x100, 0x2000, 0x1000), 0);
        assert_eq!(fill(u64::MAX, 1, u64::MAX), u64::MAX - 1);
    }
}
