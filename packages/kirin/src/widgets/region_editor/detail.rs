//! Details of the selected region: where it is, where its bytes come from, and what can be done
//! with it.

use kirin_app::memory::layout::{Backing, Block};
use zgui::prelude::*;
use zgui_ui::prelude::*;

use super::chips::PermissionLettersProps;
use super::form::Page;
use super::model::RegionEditor;
use kirin_app::text::exact_size;

/// Shows a label and its value.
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

#[component]
pub fn RegionDetail(editor: RegionEditor, block: Block, index: usize) -> impl IntoView {
    let enabled = move || editor.ready.get() && !editor.busy.get();
    let label = editor
        .overview
        .with_untracked(|o| o.labels.get(index).cloned())
        .unwrap_or_else(|| block.name.clone());
    let end = block.end().unwrap_or(block.start);
    let primary = editor.primary();
    let space = editor.options.spaces.then(|| {
        if block.space == primary {
            format!("Address space: {}", block.space)
        } else {
            format!("Overlay space: {} (not analyzed)", block.space)
        }
    });
    let length = block.length;
    let structure = editor.options.structure;
    let backing = structure.then(|| backing_rows(editor, &block).into_view());
    let flags = [block.readable, block.writable, block.executable];
    view! {
        column(class = "ki-detail") {
            column(class = "ki-detail__title") {
                text(class = "ki-detail__name kirin-mono") {{label}}
                {space.map(|space| view! { text(class = "kirin-hint") {{space}} })}
            }
            row(class = "ki-detail__actions") {
                Button(
                    size = ButtonSize::Sm,
                    variant = ButtonVariant::Outline,
                    disabled = Signal::derive_local(move || !enabled()),
                    on:click = move |_| editor.open(Page::Edit)
                ) {"Edit"}
                Button(
                    size = ButtonSize::Sm,
                    variant = ButtonVariant::Outline,
                    disabled = Signal::derive_local(move || !enabled() || length < 2),
                    on:click = move |_| editor.open(Page::Split)
                ) {"Split"}
                Button(
                    size = ButtonSize::Sm,
                    variant = ButtonVariant::Outline,
                    disabled = Signal::derive_local(move || !enabled() || editor.mergeable().is_none()),
                    on:click = move |_| editor.merge()
                ) {"Merge with next"}
                if move || structure {
                    Button(
                        size = ButtonSize::Sm,
                        variant = ButtonVariant::Outline,
                        disabled = Signal::derive_local(move || !enabled() || editor.layout.with(|l| l.blocks.len() < 2)),
                        on:click = move |_| editor.remove()
                    ) {"Remove"}
                } else {}
            }
            Separator()
            Property(label = "Start", value = format!("0x{:x}", block.start), mono = true)
            Property(label = "End", value = format!("0x{end:x}"), mono = true)
            Property(label = "Size", value = exact_size(length))
            row(class = "ki-property") {
                text(class = "ki-property__label") {"Permissions"}
                PermissionLetters(flags = flags)
            }
            {backing}
        }
    }
}

fn backing_rows(editor: RegionEditor, block: &Block) -> impl IntoView + use<> {
    let rows: Vec<(String, String, bool)> = match &block.backing {
        Backing::File {
            source,
            offset,
            initialized,
        } => {
            let mut rows = vec![
                ("Backing".into(), editor.file_name(source), false),
                ("File offset".into(), format!("0x{offset:x}"), true),
            ];
            if *initialized < block.length {
                rows.push(("From file".into(), exact_size(*initialized), false));
                rows.push((
                    "Zero-filled".into(),
                    exact_size(block.length - initialized),
                    false,
                ));
            }
            rows
        }
        Backing::Zero => vec![("Backing".into(), "Zero-filled".into(), false)],
        Backing::Mmio => vec![("Backing".into(), "MMIO registers".into(), false)],
        Backing::Unavailable => vec![("Backing".into(), "No bytes available".into(), false)],
    };
    view! {
        Separator()
        for row in move || rows.clone(), key = |row: &(String, String, bool)| row.0.clone() {
            Property(label = row.0, value = row.1, mono = row.2)
        }
    }
}
