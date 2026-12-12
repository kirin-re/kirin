//! Import C page.
//!
//! On the Import C page, the user pastes C, opens a header, or reads the debug info of the program.
//! The page previews the types that the text defines before they are imported.

use crate::state::App;
use std::path::PathBuf;

use crate::widgets::alerts::{AlertStripProps, Density, Tone};
use crate::widgets::dialogs::PickFile;
use crate::widgets::dialogs::pick_file;
use kirin_app::knowledge::types::TypeEdit;
use kirin_app::types::c;
use kirin_core::types::Provenance;
use zgui::prelude::*;
use zgui::reactive::blocking;
use zgui_editor::{Document, EditorEvent, EditorProps};
use zgui_ui::prelude::*;

use super::model::{Import, Model, View};
use super::numbers::{count, preview_list};
use crate::windows::types::c_language;

impl Model {
    /// Opens an empty Import C page.
    ///
    /// If a page is already open, this does nothing. Otherwise, an edit in progress is committed
    /// first.
    pub(crate) fn open_import(self) {
        if self.import.with_untracked(Option::is_some) {
            return;
        }
        if self.grid.editing.get_untracked().is_some() {
            self.commit_edit(super::grid::Move::Stay);
        }
        self.import_code.set_value(Document::new(""));
        self.import.set(Some(Import {
            source: "pasted C".into(),
            preview: Ok(Default::default()),
        }));
        self.error.set(None);
    }

    /// Parses the text of the page and stores the preview of the types that it defines.
    fn preview_import(self) {
        let Some(mut import) = self.import.get_untracked() else {
            return;
        };
        let text = self.import_code.with_value(Document::text);
        import.preview = c::parse(
            &text,
            &self.table_untracked(),
            self.layout,
            Provenance::Imported(import.source.clone()),
        )
        .map_err(|error| error.to_string());
        self.import.set(Some(import));
    }

    /// Replaces the text of the page with `text` and records `source` as the origin of the text.
    fn fill_import(self, source: String, text: &str) {
        self.import_code.with_value(|document| {
            document.write(vec![(0..document.len_bytes(), text.to_owned())]);
        });
        self.import.update(|import| {
            if let Some(import) = import {
                import.source = source;
            }
        });
    }

    /// Asks for a header file, loads its text into the page, and previews it.
    fn open_header(self) {
        let _ = spawn_local(async move {
            let picked = pick_file(PickFile {
                title: "Import header".into(),
                ..PickFile::default()
            })
            .await;
            let Some(path) = picked.into_iter().next() else {
                return;
            };
            let name = path.file_name().map_or_else(
                || path.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            );
            let read = blocking(move || std::fs::read(&path)).await;
            // The page may have been closed while the file was read.
            if self.import.try_with_untracked(Option::is_some) != Some(true) {
                return;
            }
            match read {
                Ok(bytes) => {
                    self.fill_import(name, &String::from_utf8_lossy(&bytes));
                    self.error.set(None);
                }
                Err(error) => self.fail(format!("Could not read {name}: {error}")),
            }
            self.preview_import();
        });
    }

    /// Returns the source file of the program and its archive member selector.
    ///
    /// Returns `None` for a raw image, which has no debug info, or if the project has no source
    /// file for the program. If `tracked` is true, the lookup is tracked, so a view that calls it
    /// updates when the project changes.
    fn debug_source(self, tracked: bool) -> Option<(PathBuf, Option<String>)> {
        let program = self.opened();
        if program.raw_image.is_some() {
            return None;
        }
        let image = self.image();
        let find = |p: &crate::state::hub::Projects| p.get(&image)?.program(&image)?.source.clone();
        let path = if tracked {
            App::get().hub.projects.with(find)
        } else {
            App::get().hub.projects.with_untracked(find)
        }?;
        let member = program.member.as_ref().map(|m| m.selector.clone());
        Some((path, member))
    }

    /// Reads the types that the debug info of the program defines into the page and previews them.
    fn open_debug_info(self) {
        let Some((path, member)) = self.debug_source(false) else {
            return;
        };
        let _ = spawn_local(async move {
            // The closure reads DWARF, or the PDB of a PE.
            let result = blocking(move || {
                kirin_app::types::debug::declarations(&path, member.as_deref())
                    .map(|(found, _)| found)
            })
            .await;
            // The page may have been closed while the debug info was read.
            if self.import.try_with_untracked(Option::is_some) != Some(true) {
                return;
            }
            match result {
                Ok(found) if found.count == 0 => self.fail("The debug info defines no types"),
                Ok(found) => {
                    self.fill_import("debug info".into(), &found.text);
                    self.error.set(None);
                }
                Err(error) => self.fail(error),
            }
            self.preview_import();
        });
    }

    /// Imports the previewed types as one saved change and shows the Layout view.
    ///
    /// The first type whose name does not start with `__anon_` is selected.
    fn finish_import(self) {
        let Some(Import {
            preview: Ok(parsed),
            source,
        }) = self.import.get_untracked()
        else {
            return;
        };
        if parsed.types.is_empty() {
            return;
        }
        let first = parsed
            .types
            .iter()
            .filter(|(_, def)| !def.name.starts_with("__anon_"))
            .map(|(id, _)| *id)
            .next();
        let label = format!("Import {} from {source}", count(parsed.types.len(), "type"));
        let edits = parsed
            .types
            .iter()
            .map(|(id, def)| TypeEdit::Set(*id, def.clone()))
            .collect();
        self.import.set(None);
        self.view.set(View::Layout);
        self.save(label, edits, first);
    }

    /// Closes the Import C page without importing.
    fn cancel_import(self) {
        self.import.set(None);
        self.error.set(None);
    }
}

/// Returns the tone, message, and importability of the text previewed in `import`.
///
/// # Returns
///
/// - An error tone with the parse error if the text does not parse. Nothing can be imported.
/// - An info tone with a hint if the text defines no types. Nothing can be imported.
/// - Otherwise, a summary of the types, the names of types that replace existing ones, and the
///   first note with the note count. The tone is a warning if there are notes, and info otherwise.
///   The types can be imported.
fn summary(import: &Import, table: &kirin_core::types::TypeTable) -> (Tone, String, bool) {
    match &import.preview {
        Err(error) => (Tone::Error, error.clone(), false),
        Ok(parsed) if parsed.types.is_empty() => (
            Tone::Info,
            "Paste C declarations or open a header. Structures, unions, enumerations, typedefs and prototypes are imported.".into(),
            false,
        ),
        Ok(parsed) => {
            let names: Vec<_> = parsed.types.iter().map(|(_, d)| d.name.as_str()).collect();
            let replaced: Vec<_> = parsed
                .types
                .iter()
                .filter(|(id, _)| table.get(*id).is_some())
                .map(|(_, d)| d.name.as_str())
                .collect();
            let mut text = format!("{}: {}", count(names.len(), "type"), preview_list(&names));
            if !replaced.is_empty() {
                text.push_str(&format!(". Replaces {}", preview_list(&replaced)));
            }
            if !parsed.warnings.is_empty() {
                text.push_str(&format!(
                    ". {}: {}",
                    count(parsed.warnings.len(), "note"),
                    parsed.warnings[0]
                ));
            }
            let tone = if parsed.warnings.is_empty() {
                Tone::Info
            } else {
                Tone::Warning
            };
            (tone, text, true)
        }
    }
}

/// Draws the Import C page with its source buttons, its messages, and its code editor.
#[component]
pub(crate) fn ImportPage(model: Model) -> impl IntoView {
    let state = Memo::new(move |_| {
        let import = model.import.get()?;
        let table = model.table.get();
        Some(summary(&import, &table))
    });
    let tone = move || state.with(|s| s.as_ref().map_or(Tone::Info, |s| s.0));
    let message = Signal::derive_local(move || {
        state.with(|s| s.as_ref().map(|s| s.1.clone()).unwrap_or_default())
    });
    let importable = move || state.with(|s| s.as_ref().is_some_and(|s| s.2));
    let source = move || {
        model.import.with(|i| {
            i.as_ref()
                .map(|i| format!("from {}", i.source))
                .unwrap_or_default()
        })
    };
    let error = move || model.error.get();
    let has_debug = move || model.debug_source(true).is_some();
    let on_event: Box<dyn Fn(EditorEvent)> = Box::new(move |event| {
        if let EditorEvent::Edited { .. } = event {
            model.preview_import();
        }
    });
    view! {
        column(class = "kirin-types-import") {
            row(class = "kirin-types-import-bar") {
                text(class = "kirin-types-import-title") {"Import C"}
                text(class = "kirin-types-muted") {{source}}
                box(class = "kirin-spacer")
                if move || has_debug() {
                    Tooltip {
                        TooltipTrigger {
                            Button(
                                variant = ButtonVariant::Ghost,
                                size = ButtonSize::Sm,
                                on:click = move |_| model.open_debug_info()
                            ) {"From debug info…"}
                        }
                        TooltipContent {"Import the types the program's debug info (DWARF or PDB) defines"}
                    }
                } else {}
                Button(
                    variant = ButtonVariant::Ghost,
                    size = ButtonSize::Sm,
                    on:click = move |_| model.open_header()
                ) {"Open header…"}
            }
            if move || error().is_some() {
                AlertStrip(
                    tone = Tone::Error,
                    message = Signal::derive_local(move || error().unwrap_or_default()),
                    density = Density::Compact
                )
            } else {}
            for tone in move || vec![tone()], key = |tone: &Tone| *tone {
                AlertStrip(tone = tone, message = message, density = Density::Compact)
            }
            Editor(
                document = model.import_code.get_value(),
                language = c_language::C,
                registry = c_language::registry(),
                on_event = on_event,
                class = "kirin-types-code"
            )
            row(class = "kirin-types-code-bar") {
                text(class = "kirin-types-hint kirin-ellipsis") {
                    "Not a preprocessor: run one first for headers built from macros. Types with an existing name replace it."
                }
                Button(
                    variant = ButtonVariant::Ghost,
                    size = ButtonSize::Sm,
                    on:click = move |_| model.cancel_import()
                ) {"Cancel"}
                Button(
                    size = ButtonSize::Sm,
                    disabled = Signal::derive_local(move || !model.ready() || !importable()),
                    on:click = move |_| model.finish_import()
                ) {"Import"}
            }
        }
    }
}
