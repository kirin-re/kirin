//! Pages to edit, create, or split a region.

use zgui::prelude::*;
use zgui::reactive::{RenderEffect, UnsyncCallback};
use zgui_ui::prelude::*;

use super::chips::PermissionTogglesProps;
use super::form::{BackingKind, Field, Page};
use super::model::RegionEditor;
use crate::widgets::controls::{SegmentedProps, TipProps};
use crate::widgets::{IconProps, icons};

/// Shows a labelled text field in which Enter saves the page and Escape closes it.
#[component]
fn TextField(
    editor: RegionEditor,
    #[prop(into)] label: String,
    value: RwSignal<String, LocalStorage>,
    #[prop(optional)] node_ref: Option<NodeRef>,
    #[prop(default = false)] refills: bool,
) -> impl IntoView {
    let on_change = refills.then(|| UnsyncCallback::new(move |_: String| editor.refill()));
    let field_ref = node_ref.unwrap_or_default();
    view! {
        row(class = "ki-property") {
            text(class = "ki-property__label") {{label.clone()}}
            Input(
                value = value,
                label = label,
                node_ref = field_ref,
                on_change = on_change,
                disabled = editor.busy,
                class = "ki-property__input",
                on:key_down = move |ev| match &ev.key {
                    Key::Named(NamedKey::Enter) => {
                        ev.prevent_default();
                        ev.stop_propagation();
                        editor.save();
                    }
                    // Escape closes the page, not the dialog around it.
                    Key::Named(NamedKey::Escape) if editor.cancel() => {
                        ev.prevent_default();
                        ev.stop_propagation();
                    }
                    _ => {}
                }
            )
        }
    }
}

/// Shows the page for `page`, which edits, creates, or splits a region.
#[component]
pub fn RegionPage(editor: RegionEditor, page: Page) -> impl IntoView {
    let form = editor.form;
    let name_ref = NodeRef::new();
    let start_ref = NodeRef::new();
    let split_ref = NodeRef::new();
    // Focuses the field in `form.focus` once that field is rendered.
    let focus = RenderEffect::new(move |_| {
        let Some(field) = form.focus.get() else {
            return;
        };
        let node = match field {
            Field::Name => name_ref,
            Field::Start => start_ref,
            Field::SplitAt => split_ref,
        };
        if node.get().is_some() {
            node.focus();
            if field != Field::Name {
                node.select_all();
            }
            form.focus.set(None);
        }
    });
    // A start that `propose_start` wrote is selected again when the field has focus so that typing
    // replaces it.
    let reselect = RenderEffect::new(move |first: Option<()>| {
        form.reselect.track();
        if first.is_some()
            && let Some(node) = start_ref.get_untracked()
            && focused_node().get_untracked() == Some(node)
        {
            start_ref.select_all();
        }
    });
    on_cleanup_local(move || {
        drop(focus);
        drop(reselect);
    });
    let name = form
        .index
        .get_untracked()
        .and_then(|i| editor.overview.with_untracked(|o| o.labels.get(i).cloned()))
        .unwrap_or_default();
    let (title, action) = match page {
        Page::Edit => (
            tr!("region-edit-title", name = name.as_str()),
            tr!("region-save"),
        ),
        Page::Create => (tr!("region-new"), tr!("region-create")),
        Page::Split => (
            tr!("region-split-title", name = name.as_str()),
            tr!("region-split"),
        ),
    };
    let options = editor.options;
    let busy = editor.busy;
    let body = if page == Page::Split {
        AnyView::new(view! {
            column(class = "ki-page__body") {
                TextField(editor, label = tr!("region-split-at"), value = form.split_at, node_ref = split_ref)
                text(class = "kirin-hint") {{tr!("region-split-hint")}}
            }
        })
    } else {
        let toggle = UnsyncCallback::new(move |index: usize| {
            form.permissions.update(|p| p[index] = !p[index]);
        });
        let kinds = options.backings();
        let backings: Vec<String> = kinds.iter().map(|kind| kind.label()).collect();
        let backing_index = {
            let kinds = kinds.clone();
            Signal::derive_local(move || {
                let backing = form.backing.get();
                kinds.iter().position(|kind| *kind == backing).unwrap_or(0)
            })
        };
        let choose_backing = UnsyncCallback::new(move |index: usize| {
            if let Some(kind) = kinds.get(index) {
                form.backing.set(*kind);
                editor.refill();
            }
        });
        AnyView::new(view! {
            column(class = "ki-page__body") {
                TextField(editor, label = tr!("column-name"), value = form.name, node_ref = name_ref)
                if move || options.structure && options.spaces {
                    TextField(editor, label = tr!("field-address-space"), value = form.space)
                } else {}
                if move || options.structure {
                    TextField(editor, label = tr!("region-start-hex"), value = form.start, node_ref = start_ref)
                    TextField(editor, label = tr!("region-length-hex"), value = form.length, refills = true)
                } else {}
                row(class = "ki-property") {
                    text(class = "ki-property__label") {{tr!("field-permissions")}}
                    PermissionToggles(flags = form.permissions, toggle = toggle, disabled = busy)
                }
                if move || options.structure {
                    row(class = "ki-property") {
                        text(class = "ki-property__label") {{tr!("field-backing")}}
                        Segmented(
                            labels = backings.clone(),
                            selected = backing_index,
                            on_select = choose_backing,
                            label = tr!("field-backing"),
                            disabled = busy
                        )
                    }
                    if move || form.backing.get() == BackingKind::File {
                        FileRow(editor)
                        TextField(editor, label = tr!("region-file-offset-hex"), value = form.offset, refills = true)
                        TextField(editor, label = tr!("region-length-from-file-hex"), value = form.initialized)
                        text(class = "kirin-hint") {{tr!("region-zero-past-file")}}
                    } else {}
                    if move || form.backing.get() == BackingKind::Mmio {
                        text(class = "kirin-hint") {{tr!("region-mmio-hint")}}
                    } else {}
                } else {}
            }
        })
    };
    view! {
        column(class = "ki-page") {
            row(class = "ki-page__head") {
                Tip(text = tr!("label-with-shortcut", label = tr!("region-back-without-saving"), shortcut = "Esc")) {
                    Button(
                        variant = ButtonVariant::Ghost,
                        size = ButtonSize::IconSm,
                        disabled = busy,
                        a11y:label = tr!("wizard-back"),
                        on:click = move |_| { editor.cancel(); }
                    ) {
                        Icon(icon = icons::CHEVRON_LEFT)
                    }
                }
                text(class = "ki-page__title") {{title}}
            }
            {body}
            row(class = "ki-page__actions") {
                Button(
                    variant = ButtonVariant::Ghost,
                    disabled = busy,
                    on:click = move |_| { editor.cancel(); }
                ) {{tr!("cancel")}}
                Button(
                    disabled = Signal::derive_local(move || busy.get() || !editor.ready.get()),
                    on:click = move |_| editor.save()
                ) {{move || if busy.get() { tr!("saving") } else { action.clone() }}}
            }
        }
    }
}

/// Shows the file that backs the region and a button to add a file.
#[component]
fn FileRow(editor: RegionEditor) -> impl IntoView {
    let form = editor.form;
    let value = Binding::controlled(
        Signal::derive_local(move || form.file.get().to_string()),
        move |next: String| {
            if let Ok(row) = next.parse::<usize>() {
                form.file.set(row);
                editor.refill();
            }
        },
    );
    let files = move || {
        editor
            .files
            .get()
            .into_iter()
            .enumerate()
            .map(|(i, f)| (i, f.name))
            .collect::<Vec<_>>()
    };
    view! {
        row(class = "ki-property") {
            text(class = "ki-property__label") {{tr!("region-file")}}
            box(class = "ki-property__input") {
                Select(value = value) {
                    SelectTrigger(size = SelectTriggerSize::Sm, label = tr!("region-file"), disabled = editor.busy) {
                        SelectValue()
                    }
                    SelectContent {
                        for entry in move || files(), key = |entry: &(usize, String)| entry.clone() {
                            SelectItem(value = entry.0.to_string(), text = entry.1.clone()) {{entry.1}}
                        }
                    }
                }
            }
            Tip(text = tr!("region-add-file-tip")) {
                Button(
                    variant = ButtonVariant::Ghost,
                    size = ButtonSize::Sm,
                    disabled = Signal::derive_local(move || editor.busy.get() || !editor.ready.get()),
                    on:click = move |_| editor.ask_for_file()
                ) {
                    Icon(icon = icons::PLUS) {}
                    {{tr!("add-file-ellipsis")}}
                }
            }
        }
    }
}
