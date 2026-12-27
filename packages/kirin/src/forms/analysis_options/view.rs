//! View of the Analysis options dialog.
//!
//! The Analysis options dialog shows the entry point, debug information, library signatures, the
//! SVD file, and discovery lanes.
//!
//! An unanalyzed program shows Not now and Analyze buttons, while an analyzed program shows
//! Cancel, Reanalyze, and Apply.

use std::path::PathBuf;

use kirin_app::types::debug::DebugFile;
use kirin_core::analysis::{Lanes, SignatureKind};
use zgui::prelude::*;
use zgui::reactive::{RenderEffect, UnsyncCallback};
use zgui_ui::prelude::*;

use super::form::{Form, Separate, folder_summary};
use crate::widgets::controls::{ErrorLineProps, TipProps};
use crate::widgets::settings::SettingsCardProps;
use crate::widgets::{IconProps, icons};

const AUTOMATIC: &str = "automatic";
const CUSTOM: &str = "custom";

/// Shows a settings row in the layout of zgui-ui's `SettingsItem` with a description that changes.
///
/// `SettingsItem` accepts a fixed description. These rows need one that follows live state (e.g.
/// files found in the signature folder).
#[component]
fn Setting(
    #[prop(into)] title: String,
    #[prop(into)] description: Signal<String, LocalStorage>,
    children: Children,
) -> impl IntoView {
    view! {
        Field(orientation = FieldOrientation::Horizontal, class = "zui-settings__item") {
            FieldContent {
                FieldLabel {{title}}
                FieldDescription {{move || description.get()}}
            }
            box(class = "zui-settings__item-control") {{children.into_view_once()}}
        }
    }
}

#[component]
pub fn AnalysisDialog(form: Form, title: String) -> impl IntoView {
    crate::widgets::controls::install();
    let title = StoredValue::new_local(title);
    // The signature folder is scanned again when the window regains focus so that files added in
    // the meantime are counted.
    if let Some(window) = try_use_window() {
        let focused = window.focused();
        let rescan = RenderEffect::new(move |first: Option<()>| {
            if focused.get() && first.is_some() {
                form.scan();
            }
        });
        on_cleanup_local(move || drop(rescan));
    }
    let intro = StoredValue::new_local(if form.analyzed() {
        tr!("form-analysis-intro-analyzed")
    } else {
        tr!("form-analysis-intro")
    });
    view! {
        DialogContent(dismiss_on_outside_press = false, class = "ki-dialog-medium") {
            column(
                class = "ki-dialog-body",
                on:key_down = move |ev| {
                    if matches!(ev.key, Key::Named(NamedKey::Enter)) && !ev.modifiers.shift() {
                        ev.prevent_default();
                        ev.stop_propagation();
                        form.confirm();
                    }
                }
            ) {
                DialogHeader {
                    DialogTitle {{move || title.get_value()}}
                    DialogDescription {{intro.get_value()}}
                }
                scroll(class = "ki-scroll-body") {
                    column(class = "ki-dialog-body") {
                        {form.entry.map(|entry| view! { EntryGroup(form, entry) }.into_view())}
                        DebugGroup(form)
                        SignatureGroup(form)
                        PeripheralGroup(form)
                        if move || form.discovery() {
                            DiscoveryGroup(form)
                        } else {}
                        ErrorLine(error = form.error)
                    }
                }
                Footer(form)
            }
        }
    }
}

#[component]
fn EntryGroup(form: Form, entry: RwSignal<String, LocalStorage>) -> impl IntoView {
    let footer = Signal::derive_local(move || {
        form.entry_changed()
            .then(|| tr!("form-analysis-entry-reanalyze"))
    });
    let changed = UnsyncCallback::new(move |_: String| form.error.set(None));
    view! {
        SettingsCard(title = tr!("section-code"), footer = footer) {
            Setting(
                title = tr!("field-entry-point"),
                description = tr!("form-analysis-entry-description")
            ) {
                Input(value = entry, on_change = changed, placeholder = tr!("none-placeholder"), label = tr!("field-entry-point"), class = "ki-narrow-input")
            }
        }
    }
}

#[component]
fn DebugGroup(form: Form) -> impl IntoView {
    let footer = Signal::derive_local(move || {
        (form.analyzed() && !form.applicable() && !form.entry_changed())
            .then(|| tr!("form-analysis-debug-reanalyze"))
    });
    let rows = move || {
        form.debug.with(|debug| {
            debug.as_ref().map(|found| {
                let mut rows = Vec::new();
                if found.dwarf || found.dwarf_file.is_some() {
                    rows.push((Separate::Dwarf, found.dwarf_file.clone()));
                }
                if let Some(pdb) = &found.pdb {
                    rows.push((Separate::Pdb, Some(pdb.clone())));
                }
                rows
            })
        })
    };
    let empty = StoredValue::new_local(if form.single() {
        tr!("form-analysis-no-debug")
    } else {
        tr!("form-analysis-no-debug-many")
    });
    view! {
        SettingsCard(title = tr!("form-analysis-debug"), footer = footer) {
            {move || match rows() {
                None => AnyView::new(view! { text(class = "kirin-hint") {{tr!("form-analysis-debug-reading")}} }),
                Some(rows) if rows.is_empty() => AnyView::new(view! { text(class = "kirin-hint") {{empty.get_value()}} }),
                Some(rows) => AnyView::new(view! {
                    for row in move || rows.clone(), key = |row: &(Separate, Option<DebugFile>)| row.0 {
                        DebugRow(form, kind = row.0, file = row.1)
                    }
                }),
            }}
        }
    }
}

/// Shows the row of a debug format.
///
/// The row shows a switch when the debug information is available. When `file` is
/// [`DebugFile::Missing`], the row shows a button that chooses the separate file instead.
#[component]
fn DebugRow(form: Form, kind: Separate, file: Option<DebugFile>) -> impl IntoView {
    let title = match kind {
        Separate::Pdb => "PDB",
        Separate::Dwarf => "DWARF",
    };
    let on = Binding::controlled(
        Signal::derive_local(move || {
            form.options.with(|o| match kind {
                Separate::Pdb => o.pdb,
                Separate::Dwarf => o.dwarf,
            })
        }),
        move |checked: bool| {
            form.options.update(|o| match kind {
                Separate::Pdb => o.pdb = checked,
                Separate::Dwarf => o.dwarf = checked,
            })
        },
    );
    match file {
        None => AnyView::new(view! {
            Setting(
                title = title,
                description = tr!("form-analysis-dwarf-description")
            ) {
                Switch(checked = on, a11y:label = title)
            }
        }),
        Some(DebugFile::Found(path)) => AnyView::new(view! {
            Setting(
                title = title,
                description = tr!(
                    "form-analysis-debug-file-description",
                    file = kirin_app::text::file_name(&path),
                )
            ) {
                Switch(checked = on, a11y:label = title)
            }
        }),
        Some(DebugFile::Missing { name }) => {
            let description = match kind {
                Separate::Pdb => tr!("form-analysis-pdb-missing", file = name),
                Separate::Dwarf => tr!("form-analysis-debug-file-missing", file = name),
            };
            AnyView::new(view! {
                Setting(title = title, description = description) {
                    Button(
                        variant = ButtonVariant::Outline,
                        size = ButtonSize::Sm,
                        on:click = move |_| form.choose_debug_file(kind)
                    ) {{tr!("choose-ellipsis")}}
                }
            })
        }
    }
}

#[component]
fn SignatureGroup(form: Form) -> impl IntoView {
    let place = kirin_app::text::tilde(&kirin_app::preferences::signature_folder());
    let summary = Signal::derive_local(move || {
        form.folder_files
            .with(|files| folder_summary(files.as_deref(), &place))
    });
    let folder = Binding::controlled(
        Signal::derive_local(move || form.options.with(|o| o.folder)),
        move |on: bool| form.options.update(|o| o.folder = on),
    );
    let files = move || {
        form.options
            .with(|o| o.signatures.iter().cloned().enumerate().collect::<Vec<_>>())
    };
    view! {
        SettingsCard(title = tr!("library-signatures")) {
            Setting(title = tr!("signature-folder"), description = summary) {
                Tip(text = tr!("form-analysis-signature-folder-tip")) {
                    Button(
                        variant = ButtonVariant::Ghost,
                        size = ButtonSize::Sm,
                        on:click = move |_| {
                            let folder = kirin_app::preferences::signature_folder();
                            // The folder is created on first use so that the user can fill it.
                            let _ = std::fs::create_dir_all(&folder);
                            if let Err(error) = opener::open(&folder) {
                                log::warn!(target: "kirin::ui", "Could not open {}: {error}", folder.display());
                            }
                        }
                    ) {{tr!("open")}}
                }
                Switch(checked = folder, a11y:label = tr!("signature-folder"))
            }
            Setting(
                title = tr!("form-analysis-program-signatures"),
                description = tr!("form-analysis-program-signatures-description")
            ) {
                Button(
                    variant = ButtonVariant::Outline,
                    size = ButtonSize::Sm,
                    on:click = move |_| form.add_files()
                ) {{tr!("add-ellipsis")}}
            }
            if move || form.options.with(|o| !o.signatures.is_empty()) {
                ItemGroup(class = "kirin-item-list") {
                    for entry in move || files(), key = |entry: &(usize, PathBuf)| entry.clone() {
                        SignatureFile(form, index = entry.0, path = entry.1)
                    }
                }
            } else {}
        }
    }
}

#[component]
fn SignatureFile(form: Form, index: usize, path: PathBuf) -> impl IntoView {
    let kind = SignatureKind::of(&path).map_or("", SignatureKind::label);
    let full = path.display().to_string();
    view! {
        Item(size = ItemSize::Sm) {
            ItemMedia { Icon(icon = icons::FILE, class = "kirin-muted") }
            ItemContent(class = "kirin-item-text") {
                Tip(text = full) {
                    ItemTitle {{kirin_app::text::file_name(&path)}}
                }
            }
            ItemActions {
                text(class = "kirin-hint") {{kind}}
                Tip(text = tr!("remove")) {
                    Button(
                        variant = ButtonVariant::Ghost,
                        size = ButtonSize::IconXs,
                        a11y:label = tr!("remove"),
                        on:click = move |_| form.options.update(|o| {
                            if index < o.signatures.len() {
                                o.signatures.remove(index);
                            }
                        })
                    ) {
                        Icon(icon = icons::X)
                    }
                }
            }
        }
    }
}

/// Shows the CMSIS-SVD file of the device. Kirin reads it to name and type the memory-mapped
/// peripheral registers.
#[component]
fn PeripheralGroup(form: Form) -> impl IntoView {
    let chosen = move || form.options.with(|o| o.svd.clone());
    let description = Signal::derive_local(move || match chosen() {
        None => tr!("form-analysis-svd-description"),
        Some(id) => match kirin_app::project::registered_name(&id) {
            Some(name) => tr!("form-analysis-svd-chosen", file = name),
            None => tr!("form-analysis-svd-unavailable"),
        },
    });
    view! {
        SettingsCard(title = tr!("form-analysis-peripherals")) {
            Setting(title = tr!("form-analysis-svd-file"), description = description) {
                if move || chosen().is_some() {
                    Tip(text = tr!("form-analysis-svd-remove")) {
                        Button(
                            variant = ButtonVariant::Ghost,
                            size = ButtonSize::IconXs,
                            a11y:label = tr!("form-analysis-svd-remove"),
                            on:click = move |_| form.options.update(|o| o.svd = None)
                        ) {
                            Icon(icon = icons::X)
                        }
                    }
                } else {}
                Button(
                    variant = ButtonVariant::Outline,
                    size = ButtonSize::Sm,
                    on:click = move |_| form.choose_svd()
                ) {{tr!("choose-ellipsis")}}
            }
        }
    }
}

#[component]
fn DiscoveryGroup(form: Form) -> impl IntoView {
    let custom = move || form.options.with(|o| matches!(o.lanes, Lanes::Fixed(_)));
    let mode = Binding::controlled(
        Signal::derive_local(move || if custom() { CUSTOM } else { AUTOMATIC }.to_owned()),
        move |choice: String| {
            form.options.update(|o| {
                o.lanes = if choice == CUSTOM {
                    Lanes::Fixed(0)
                } else {
                    Lanes::Automatic
                }
            });
            form.error.set(None);
        },
    );
    view! {
        SettingsCard(title = tr!("form-analysis-discovery")) {
            Setting(
                title = tr!("form-analysis-lanes"),
                description = tr!("form-analysis-lanes-description")
            ) {
                box(class = "ki-narrow-input") {
                    Select(value = mode) {
                        SelectTrigger(size = SelectTriggerSize::Sm, label = tr!("form-analysis-lanes")) {SelectValue()}
                        SelectContent {
                            SelectItem(value = AUTOMATIC) {{tr!("automatic")}}
                            SelectItem(value = CUSTOM) {{tr!("custom")}}
                        }
                    }
                }
            }
            if move || custom() {
                Setting(title = tr!("field-count"), description = tr!("form-analysis-lanes-range")) {
                    Input(value = form.count, label = tr!("field-count"), class = "ki-count-input")
                }
            } else {}
        }
    }
}

/// Shows Not now and Analyze, or Cancel, Reanalyze, and Apply for an analyzed program.
#[component]
fn Footer(form: Form) -> impl IntoView {
    let analyzed = form.analyzed();
    let applicable = move || form.applicable();
    view! {
        row(class = "ki-dialog-actions ki-dialog-actions--end") {
            Button(variant = ButtonVariant::Outline, size = ButtonSize::Sm, on:click = move |_| form.modal.close()) {
                {if analyzed { tr!("cancel") } else { tr!("not-now") }}
            }
            if move || !analyzed {
                Button(size = ButtonSize::Sm, on:click = move |_| form.analyze()) {{tr!("analyze")}}
            } else {
                Button(variant = ButtonVariant::Outline, size = ButtonSize::Sm, on:click = move |_| form.analyze()) {{tr!("reanalyze")}}
                if move || applicable() {
                    Button(size = ButtonSize::Sm, on:click = move |_| form.apply()) {{tr!("apply")}}
                } else {
                    Tip(text = tr!("form-analysis-apply-unavailable")) {
                        Button(size = ButtonSize::Sm, disabled = true) {{tr!("apply")}}
                    }
                }
            }
        }
    }
}
