//! The page for editing, creating or splitting a region.
//!
//! The fields live as long as the editor, and opening a page fills them from the region.

use zgui::prelude::*;

use kirin_app::memory::layout::Backing;

use super::model::Values;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Edit,
    Create,
    Split,
}

/// A field a page focuses when it opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Name,
    Start,
    SplitAt,
}

#[derive(Copy, Clone)]
pub struct Form {
    pub page: RwSignal<Option<Page>, LocalStorage>,
    pub index: RwSignal<Option<usize>, LocalStorage>,
    pub split_at: RwSignal<String, LocalStorage>,
    pub name: RwSignal<String, LocalStorage>,
    pub space: RwSignal<String, LocalStorage>,
    pub start: RwSignal<String, LocalStorage>,
    pub length: RwSignal<String, LocalStorage>,
    pub offset: RwSignal<String, LocalStorage>,
    pub initialized: RwSignal<String, LocalStorage>,
    /// Read, write, execute.
    pub permissions: RwSignal<[bool; 3], LocalStorage>,
    pub backing: RwSignal<BackingKind, LocalStorage>,
    /// Which of the editor's files backs the region.
    pub file: RwSignal<usize, LocalStorage>,
    /// Number of bytes read from the file, as the editor last filled it in.
    ///
    /// While the field still holds this value, changing the length, offset, file or backing fills
    /// it in again. It becomes `None` once the user types a value.
    pub auto: StoredValue<Option<u64>, LocalStorage>,
    /// The field to focus once the page is shown.
    pub focus: RwSignal<Option<Field>, LocalStorage>,
    /// Bumped when the start field was rewritten, to select it again while it has focus.
    pub reselect: RwSignal<u64, LocalStorage>,
}

/// Backing of the bytes of a region, as its page offers the choice.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BackingKind {
    #[default]
    File,
    Zero,
    Mmio,
    Unavailable,
}

impl BackingKind {
    /// Returns the kind of `backing`.
    pub fn of(backing: &Backing) -> Self {
        match backing {
            Backing::File { .. } => Self::File,
            Backing::Zero => Self::Zero,
            Backing::Mmio => Self::Mmio,
            Backing::Unavailable => Self::Unavailable,
        }
    }

    /// Returns the label of the kind's choice.
    pub fn label(self) -> &'static str {
        match self {
            Self::File => "File",
            Self::Zero => "Zero-filled",
            Self::Mmio => "MMIO",
            Self::Unavailable => "Unavailable",
        }
    }
}

impl Form {
    pub fn new() -> Self {
        let text = || RwSignal::new_local(String::new());
        Self {
            page: RwSignal::new_local(None),
            index: RwSignal::new_local(None),
            split_at: text(),
            name: text(),
            space: text(),
            start: text(),
            length: text(),
            offset: text(),
            initialized: text(),
            permissions: RwSignal::new_local([true, false, false]),
            backing: RwSignal::new_local(BackingKind::File),
            file: RwSignal::new_local(0),
            auto: StoredValue::new_local(None),
            focus: RwSignal::new_local(None),
            reselect: RwSignal::new_local(0),
        }
    }

    pub fn values(self, page: Page) -> Values {
        Values {
            page: Some(page),
            split_at: self.split_at.get_untracked(),
            name: self.name.get_untracked(),
            space: self.space.get_untracked(),
            start: self.start.get_untracked(),
            length: self.length.get_untracked(),
            offset: self.offset.get_untracked(),
            initialized: self.initialized.get_untracked(),
            permissions: self.permissions.get_untracked(),
            backing: self.backing.get_untracked(),
        }
    }
}
