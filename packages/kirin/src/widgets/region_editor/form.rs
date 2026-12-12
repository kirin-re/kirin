//! Form of the region page, which edits, creates, or splits a region.
//!
//! The editor owns the fields, which live as long as the editor does. Opening a page fills them
//! from the region.

use zgui::prelude::*;

use kirin_app::memory::layout::Backing;

use super::model::Values;

/// Operation for which a region page is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Edit,
    Create,
    Split,
}

/// Field that a page focuses when it opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Name,
    Start,
    SplitAt,
}

/// State of the region page. It lives as long as the editor that owns it.
#[derive(Copy, Clone)]
pub struct Form {
    /// Page that is open, or `None` if no page is open.
    pub page: RwSignal<Option<Page>, LocalStorage>,
    /// Index of the region that the page edits, or `None` for a new region.
    pub index: RwSignal<Option<usize>, LocalStorage>,
    pub split_at: RwSignal<String, LocalStorage>,
    pub name: RwSignal<String, LocalStorage>,
    pub space: RwSignal<String, LocalStorage>,
    pub start: RwSignal<String, LocalStorage>,
    pub length: RwSignal<String, LocalStorage>,
    pub offset: RwSignal<String, LocalStorage>,
    pub initialized: RwSignal<String, LocalStorage>,
    /// Read, Write, and Execute flags. Index 0 is Read, 1 is Write, and 2 is Execute.
    pub permissions: RwSignal<[bool; 3], LocalStorage>,
    pub backing: RwSignal<BackingKind, LocalStorage>,
    /// Index of the file of the editor that backs the region.
    pub file: RwSignal<usize, LocalStorage>,
    /// Value of `initialized` that the editor last set or accepted, or `None`.
    ///
    /// While `initialized` still has this value, a change to the length, offset, file, or backing
    /// fills it in again. Once the user types another value, the editor leaves it alone.
    pub auto: StoredValue<Option<u64>, LocalStorage>,
    /// Field to focus once the page is shown.
    pub focus: RwSignal<Option<Field>, LocalStorage>,
    /// Counter incremented each time the start field is rewritten so that the field selects its
    /// text again while it has focus.
    pub reselect: RwSignal<u64, LocalStorage>,
}

/// Backing choices that a region page offers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BackingKind {
    #[default]
    File,
    Zero,
    Mmio,
    Unavailable,
}

impl BackingKind {
    /// Returns the choice that matches `backing`.
    pub fn of(backing: &Backing) -> Self {
        match backing {
            Backing::File { .. } => Self::File,
            Backing::Zero => Self::Zero,
            Backing::Mmio => Self::Mmio,
            Backing::Unavailable => Self::Unavailable,
        }
    }

    /// Returns the label that the page shows for this choice.
    pub fn label(self) -> String {
        match self {
            Self::File => tr!("region-backing-file"),
            Self::Zero => tr!("region-zero-filled"),
            Self::Mmio => tr!("region-backing-mmio"),
            Self::Unavailable => tr!("region-backing-unavailable"),
        }
    }
}

impl Form {
    /// Returns a form with empty fields and no page open.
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

    /// Reads the fields into the values of `page` without tracking them.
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
