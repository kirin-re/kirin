//! Place in memory, byte source, and actions of the selected region.

use kirin_app::memory::layout::{Backing, Block};
use zgui::prelude::*;
use zgui_ui::prelude::*;

use super::chips::PermissionLettersProps;
use super::form::Page;
use super::model::RegionEditor;
use kirin_app::text::exact_size;

/// Shows a label and its value in a row. `mono` sets the value in the code font.
#[component]
pub fn Property(
    #[prop(into)] label: String,
    #[prop(into)] value: String,
    #[prop(default = false)] mono: bool,
) -> impl IntoView {
    view! {
        row(class = "ki-property") {
            text(class = "ki-property__label") {{label}}
            text(class = "ki-property__value", class:kirin-mono = mono) {{value}}
        }
    }
}

/// Action on the selected region. It is offered as a button or in the context menu of the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Action {
    Edit,
    Split,
    Merge,
    Remove,
}

impl Action {
    /// Returns the actions that `editor` offers.
    ///
    /// Remove is offered only when the editor can change the structure.
    pub(super) fn offered(editor: RegionEditor) -> &'static [Action] {
        if editor.options.structure {
            &[Action::Edit, Action::Split, Action::Merge, Action::Remove]
        } else {
            &[Action::Edit, Action::Split, Action::Merge]
        }
    }

    pub(super) fn label(self) -> String {
        match self {
            Action::Edit => tr!("edit-ellipsis"),
            Action::Split => tr!("region-split-ellipsis"),
            Action::Merge => tr!("region-merge-with-next"),
            Action::Remove => tr!("remove"),
        }
    }

    /// Returns `true` if the action can run on the selected region now.
    ///
    /// Split needs a region of at least two bytes. Merge needs a next region with which the region
    /// can merge. Remove needs at least two regions.
    pub(super) fn enabled(self, editor: RegionEditor) -> bool {
        if !editor.ready.get() || editor.busy.get() || editor.editing() {
            return false;
        }
        let Some(index) = editor.selected.get() else {
            return false;
        };
        match self {
            Action::Edit => true,
            Action::Split => editor
                .layout
                .with(|l| l.blocks.get(index).is_some_and(|b| b.length >= 2)),
            Action::Merge => editor.mergeable().is_some(),
            Action::Remove => editor.layout.with(|l| l.blocks.len() >= 2),
        }
    }

    pub(super) fn run(self, editor: RegionEditor) {
        match self {
            Action::Edit => editor.open(Page::Edit),
            Action::Split => editor.open(Page::Split),
            Action::Merge => editor.merge(),
            Action::Remove => editor.remove(),
        }
    }
}

/// Shows the details of `block`, the region at `index`.
#[component]
pub fn RegionDetail(editor: RegionEditor, block: Block, index: usize) -> impl IntoView {
    let label = editor
        .overview
        .with_untracked(|o| o.labels.get(index).cloned())
        .unwrap_or_else(|| block.name.clone());
    let end = block.end().unwrap_or(block.start);
    let primary = editor.primary();
    let space = editor.options.spaces.then(|| {
        if block.space == primary {
            tr!("region-address-space", space = block.space.as_str())
        } else {
            tr!("region-overlay-space", space = block.space.as_str())
        }
    });
    let length = block.length;
    let backing = editor
        .options
        .structure
        .then(|| backing_rows(editor, &block).into_view());
    let flags = [block.readable, block.writable, block.executable];
    view! {
        column(class = "ki-detail") {
            column(class = "ki-detail__title") {
                text(class = "ki-detail__name kirin-mono") {{label}}
                {space.map(|space| view! { text(class = "kirin-hint") {{space}} })}
            }
            row(class = "ki-detail__actions") {
                for action in move || Action::offered(editor).to_vec(), key = |action: &Action| *action {
                    Button(
                        size = ButtonSize::Sm,
                        variant = ButtonVariant::Outline,
                        disabled = Signal::derive_local(move || !action.enabled(editor)),
                        on:click = move |_| action.run(editor)
                    ) {{action.label()}}
                }
            }
            Separator()
            Property(label = tr!("field-start"), value = format!("0x{:x}", block.start), mono = true)
            Property(label = tr!("field-end"), value = format!("0x{end:x}"), mono = true)
            Property(label = tr!("column-size"), value = exact_size(length))
            row(class = "ki-property") {
                text(class = "ki-property__label") {{tr!("field-permissions")}}
                PermissionLetters(flags = flags)
            }
            {backing}
        }
    }
}

/// Returns the rows that show the source of the bytes of `block`.
///
/// For a file region, the rows also give how many bytes come from the file and how many are
/// zero-filled. Both counts appear only when the file does not fill the region.
fn backing_rows(editor: RegionEditor, block: &Block) -> impl IntoView + use<> {
    let rows: Vec<(String, String, bool)> = match &block.backing {
        Backing::File {
            source,
            offset,
            initialized,
        } => {
            let mut rows = vec![
                (tr!("field-backing"), editor.file_name(source), false),
                (tr!("field-file-offset"), format!("0x{offset:x}"), true),
            ];
            if *initialized < block.length {
                rows.push((tr!("region-from-file"), exact_size(*initialized), false));
                rows.push((
                    tr!("region-zero-filled"),
                    exact_size(block.length - initialized),
                    false,
                ));
            }
            rows
        }
        Backing::Zero => vec![(tr!("field-backing"), tr!("region-zero-filled"), false)],
        Backing::Mmio => vec![(tr!("field-backing"), tr!("region-mmio-registers"), false)],
        Backing::Unavailable => vec![(tr!("field-backing"), tr!("region-no-bytes"), false)],
    };
    view! {
        Separator()
        for row in move || rows.clone(), key = |row: &(String, String, bool)| row.0.clone() {
            Property(label = row.0, value = row.1, mono = row.2)
        }
    }
}
