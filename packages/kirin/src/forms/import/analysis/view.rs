//! Draws the Analysis options dialog.
//!
//! It shows the entry point, debug information, library signatures, the SVD file and discovery
//! lanes. A program that has not been analyzed gets Not now and Analyze buttons, and an analyzed
//! one gets Cancel, Reanalyze and Apply.

use std::path::PathBuf;

use kirin_app::types::debug::DebugFile;
use kirin_core::analysis::{Lanes, SignatureKind};
use zgui::prelude::*;
use zgui::reactive::{RenderEffect, UnsyncCallback};
use zgui_ui::prelude::*;

use super::form::{Form, Separate, folder_summary};
use crate::widgets::controls::{ErrorLineProps, TipProps};
use crate::widgets::{IconProps, icons};

const AUTOMATIC: &str = "Automatic";
const CUSTOM: &str = "Custom";

/// Shows a settings row in the layout of zgui-ui's `SettingsItem`, with a description that changes.
///
/// `SettingsItem` takes a fixed description, and these rows describe live state such as the
/// files found in the signature folder.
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

/// Shows a titled group of settings with an optional note under them.
#[component]
fn Group(
    #[prop(into)] title: String,
    #[prop(into, default = Signal::stored_local(None))] footer: Signal<
        Option<String>,
        LocalStorage,
    >,
    children: Children,
) -> impl IntoView {
    view! {
        SettingsGroup {
            SettingsGroupLabel {{title}}
            {children.into_view_once()}
            if move || footer.with(Option::is_some) {
                FieldDescription {{move || footer.get().unwrap_or_default()}}
            } else {}
        }
    }
}

#[component]
pub fn AnalysisDialog(form: Form, title: String) -> impl IntoView {
    crate::widgets::controls::install();
    let title = StoredValue::new_local(title);
    // Files added to the signature folder while the dialog is open are counted when Kirin is
    // back in front.
    if let Some(window) = try_use_window() {
        let focused = window.focused();
        let rescan = RenderEffect::new(move |first: Option<()>| {
            if focused.get() && first.is_some() {
                form.scan();
            }
        });
        on_cleanup_local(move || drop(rescan));
    }
    let intro = if form.analyzed() {
        "Apply changes how functions are automatically labeled for analysis-related actions. \
         \"Reanalyze\" will rerun the analysis sweep across the whole program again."
    } else {
        "Analysis uses available information to identify code and data in the program. Settings \
         configured here will also affect future actions through the Analysis menu."
    };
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
                    DialogDescription {{intro}}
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
            .then(|| "A new entry point applies by reanalyzing.".to_owned())
    });
    let changed = UnsyncCallback::new(move |_: String| form.error.set(None));
    view! {
        Group(title = "Code", footer = footer) {
            Setting(
                title = "Entry point",
                description = "Where analysis starts, in hexadecimal. Without one, it starts where you disassemble."
            ) {
                Input(value = entry, on_change = changed, placeholder = "None", label = "Entry point", class = "ki-narrow-input")
            }
        }
    }
}

#[component]
fn DebugGroup(form: Form) -> impl IntoView {
    let footer = Signal::derive_local(move || {
        (form.analyzed() && !form.applicable() && !form.entry_changed())
            .then(|| "Debug information changes apply by reanalyzing.".to_owned())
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
    let empty = if form.single() {
        "No debug information available for this program."
    } else {
        "No debug information available for these programs."
    };
    view! {
        Group(title = "Debug information", footer = footer) {
            {move || match rows() {
                None => AnyView::new(view! { text(class = "kirin-hint") {"Reading debug information…"} }),
                Some(rows) if rows.is_empty() => AnyView::new(view! { text(class = "kirin-hint") {{empty}} }),
                Some(rows) => AnyView::new(view! {
                    for row in move || rows.clone(), key = |row: &(Separate, Option<DebugFile>)| row.0 {
                        DebugRow(form, kind = row.0, file = row.1)
                    }
                }),
            }}
        }
    }
}

/// Shows the row of a debug format: a switch when its debug information is at hand.
///
/// `file` names the separate file, when there is one. When the debug information is not at hand,
/// the row offers a way to choose the separate file.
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
                description = "Import types, function signatures and labels from the program's DWARF debug information."
            ) {
                Switch(checked = on, a11y:label = title)
            }
        }),
        Some(DebugFile::Found(path)) => AnyView::new(view! {
            Setting(
                title = title,
                description = format!(
                    "Import types, function signatures and labels from {}.",
                    kirin_app::text::file_name(&path)
                )
            ) {
                Switch(checked = on, a11y:label = title)
            }
        }),
        Some(DebugFile::Missing { name }) => {
            let description = match kind {
                Separate::Pdb => format!(
                    "This program was linked with {name}, which was not found beside it. Choose it to import its types, function signatures and labels."
                ),
                Separate::Dwarf => format!(
                    "This program's debug information is in a separate file, {name}, which was not found. Install its debug package or choose the file."
                ),
            };
            AnyView::new(view! {
                Setting(title = title, description = description) {
                    Button(
                        variant = ButtonVariant::Outline,
                        size = ButtonSize::Sm,
                        on:click = move |_| form.choose_debug_file(kind)
                    ) {"Choose…"}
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
        Group(title = "Library signatures") {
            Setting(title = "Signature folder", description = summary) {
                Tip(text = "Show the folder to add signature files to it") {
                    Button(
                        variant = ButtonVariant::Ghost,
                        size = ButtonSize::Sm,
                        on:click = move |_| {
                            let folder = kirin_app::preferences::signature_folder();
                            // Created on first use, so it can be filled.
                            let _ = std::fs::create_dir_all(&folder);
                            crate::desktop::open(&folder);
                        }
                    ) {"Open"}
                }
                Switch(checked = folder, a11y:label = "Signature folder")
            }
            Setting(
                title = "This program's files",
                description = "FLIRT .sig and Function ID .fid files matched here only."
            ) {
                Button(
                    variant = ButtonVariant::Outline,
                    size = ButtonSize::Sm,
                    on:click = move |_| form.add_files()
                ) {"Add…"}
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
                Tip(text = "Remove") {
                    Button(
                        variant = ButtonVariant::Ghost,
                        size = ButtonSize::IconXs,
                        a11y:label = "Remove",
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

/// Shows the SVD file, which names and types the device's memory-mapped peripheral registers.
#[component]
fn PeripheralGroup(form: Form) -> impl IntoView {
    let chosen = move || form.options.with(|o| o.svd.clone());
    let description = Signal::derive_local(move || {
        match chosen() {
        None => "Name and type memory-mapped peripheral registers from the CMSIS-SVD file of the device.".to_owned(),
        Some(id) => match kirin_app::project::registered_name(&id) {
            Some(name) => format!("Peripheral registers are named and typed from {name}."),
            None => "The SVD file is unavailable. Choose it again.".to_owned(),
        },
    }
    });
    view! {
        Group(title = "Peripherals") {
            Setting(title = "SVD file", description = description) {
                if move || chosen().is_some() {
                    Tip(text = "Remove the SVD file") {
                        Button(
                            variant = ButtonVariant::Ghost,
                            size = ButtonSize::IconXs,
                            a11y:label = "Remove the SVD file",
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
                ) {"Choose…"}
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
        Group(title = "Function discovery") {
            Setting(
                title = "Lanes",
                description = "Function discovery analyzes code in parallel. Fewer lanes use less memory, but will be slower."
            ) {
                box(class = "ki-narrow-input") {
                    Select(value = mode) {
                        SelectTrigger(size = SelectTriggerSize::Sm, label = "Lanes") {SelectValue()}
                        SelectContent {
                            SelectItem(value = AUTOMATIC) {"Automatic"}
                            SelectItem(value = CUSTOM) {"Custom"}
                        }
                    }
                }
            }
            if move || custom() {
                Setting(title = "Count", description = "From 1 to 256.") {
                    Input(value = form.count, label = "Count", class = "ki-count-input")
                }
            } else {}
        }
    }
}

/// Shows Not now and Analyze, or for an analyzed program Cancel, Reanalyze and Apply.
#[component]
fn Footer(form: Form) -> impl IntoView {
    let analyzed = form.analyzed();
    let applicable = move || form.applicable();
    view! {
        row(class = "ki-dialog-actions ki-dialog-actions--end") {
            Button(variant = ButtonVariant::Outline, on:click = move |_| form.modal.close()) {
                {if analyzed { "Cancel" } else { "Not now" }}
            }
            if move || !analyzed {
                Button(on:click = move |_| form.analyze()) {"Analyze"}
            } else {
                Button(variant = ButtonVariant::Outline, on:click = move |_| form.analyze()) {"Reanalyze"}
                if move || applicable() {
                    Button(on:click = move |_| form.apply()) {"Apply"}
                } else {
                    Tip(text = "Debug information and entry point changes need Reanalyze") {
                        Button(disabled = true) {"Apply"}
                    }
                }
            }
        }
    }
}
