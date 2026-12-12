//! Memory regions window.
//!
//! The Memory regions window edits how the bytes of a program are mapped into memory.
//!
//! The regions of the loader never change. The user's edits are saved in the project and applied on
//! top of them. Each image has at most one window. Opening it again raises the window and reveals
//! the requested region.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use crate::state::App;
use crate::widgets::dialogs::PickFile;
use crate::widgets::dialogs::pick_file;
use kirin_app::context::ProgramContext;
use kirin_app::knowledge::Knowledge;
use kirin_app::memory::layout::Layout;
use kirin_core::program::Program;
use zgui::prelude::*;
use zgui::reactive::{RenderEffect, UnsyncCallback};
use zgui_ui::prelude::*;

use crate::widgets::controls::TipProps;
use crate::widgets::region_editor::{FileChoice, Options, RegionEditor, RegionEditorViewProps};
use crate::widgets::window::{WindowBarProps, WindowFrameProps};
use crate::widgets::{IconProps, icons};

thread_local! {
    /// Region editor of each open window, keyed by image.
    static EDITORS: RefCell<HashMap<String, RegionEditor>> = RefCell::new(HashMap::new());
}

fn key(image: &str) -> String {
    format!("kirin.memory:{image}")
}

/// Opens the Memory regions window, or raises it if it is already open, at the region that contains
/// the address of the context.
///
/// If `edit` is true, also opens the edit page for that region. `source` is the original binary,
/// against which a saved layout is checked.
pub fn open(context: ProgramContext, source: Option<PathBuf>, edit: bool) {
    let app = App::get();
    let image = context.program.image.clone();
    let space = context.program.address_space.clone();
    let address = context.address();
    if let Some(handle) = app.dialogs.get(&key(&image)) {
        handle.focus();
        if let Some(editor) = EDITORS.with(|e| e.borrow().get(&image).copied()) {
            editor.reveal(&space, address, edit);
        }
        return;
    }
    let title = format!("Memory regions: {}", context.program.name);
    let options = crate::widgets::window::options(title.clone())
        .with_size(980.0, 620.0)
        .with_min_size(640.0, 420.0);
    // The window is built later, when the scope of the caller (e.g. a palette row) may
    // already be gone. The closure therefore moves in plain clones instead of stored values.
    let opened = app.dialogs.open(key(&image), options, move || {
        let manager = Manager::new(context.clone(), source.clone(), edit);
        view! { MemoryWindow(manager, title = title.clone()) }
    });
    if opened.is_none() {
        log::warn!(target: "kirin::ui", "Could not open the Memory regions window");
    }
}

#[derive(Copy, Clone)]
struct Manager {
    image: StoredValue<String, LocalStorage>,
    source: StoredValue<Option<PathBuf>, LocalStorage>,
    context: StoredValue<ProgramContext, LocalStorage>,
    editor: RegionEditor,
    busy: RwSignal<bool, LocalStorage>,
    /// Project revision that the editor shows.
    revision: StoredValue<u64, LocalStorage>,
}

/// Returns the files from which regions can read. The file of the program comes first, followed by
/// the other files that the project embeds.
fn files(document: &Knowledge, program: &Program) -> Vec<FileChoice> {
    let primary = program.source_identity();
    let own = document
        .sources()
        .iter()
        .find(|source| source.id == primary);
    let mut files = vec![FileChoice {
        id: None,
        name: format!(
            "{} (program)",
            own.map_or(program.name.as_str(), |source| source.name.as_str())
        ),
        length: own.map(|source| source.size),
    }];
    files.extend(
        document
            .sources()
            .iter()
            .filter(|source| source.id != primary)
            .map(|source| FileChoice {
                id: Some(source.id.clone()),
                name: source.name.clone(),
                length: Some(source.size),
            }),
    );
    files
}

impl Manager {
    fn new(context: ProgramContext, source: Option<PathBuf>, edit: bool) -> Self {
        let image = context.program.image.clone();
        let document = crate::project::knowledge::snapshot(&image);
        let layout = document
            .as_ref()
            .and_then(|d| d.memory_layout(&context.program).ok().flatten().cloned())
            .unwrap_or_else(|| Layout::from_program(&context.program));
        let primary = context.program.address_space.clone();
        let address = context.address();
        let selected = layout.blocks.iter().position(|b| {
            b.space == primary && b.start <= address && b.end().is_some_and(|end| address < end)
        });
        let editor = RegionEditor::new(
            layout,
            primary.clone(),
            selected,
            Options {
                structure: true,
                spaces: true,
                mmio: false,
            },
        );
        if let Some(document) = &document {
            editor.set_files(files(document, &context.program), None);
        }
        let manager = Self {
            image: StoredValue::new_local(image),
            source: StoredValue::new_local(source),
            context: StoredValue::new_local(context),
            editor,
            busy: RwSignal::new_local(false),
            revision: StoredValue::new_local(document.map_or(0, |d| d.revision())),
        };
        editor.on_commit(move |layout| manager.commit(Some(layout)));
        editor.on_add_file(move || manager.add_file());
        if edit {
            editor.reveal(&primary, address, true);
        }
        manager
    }

    fn image(self) -> String {
        self.image.get_value()
    }

    fn document(self) -> Option<Arc<Knowledge>> {
        crate::project::knowledge::snapshot(&self.image())
    }

    /// Returns `true` if a view of the program is open.
    fn source_open(self) -> bool {
        let image = self.image();
        App::get()
            .hub
            .contexts
            .with(|c| c.values().any(|context| context.program.image == image))
    }

    fn source_open_untracked(self) -> bool {
        let image = self.image();
        App::get()
            .hub
            .contexts
            .with_untracked(|c| c.values().any(|context| context.program.image == image))
    }

    /// Returns the baseline of the program as analysis last published it.
    ///
    /// If analysis has not published one, returns the program that a view shows.
    fn baseline(self) -> Option<Arc<Program>> {
        let image = self.image();
        App::get()
            .hub
            .baselines
            .with(|b| b.get(&image).map(|b| b.view.program.clone()))
            .or_else(|| {
                App::get().hub.contexts.with(|c| {
                    c.values()
                        .find(|context| context.program.image == image)
                        .map(|context| context.program.clone())
                })
            })
    }

    /// Returns the baseline without tracking.
    fn baseline_untracked(self) -> Option<Arc<Program>> {
        let image = self.image();
        App::get()
            .hub
            .baselines
            .with_untracked(|b| b.get(&image).map(|b| b.view.program.clone()))
            .or_else(|| {
                App::get().hub.contexts.with_untracked(|c| {
                    c.values()
                        .find(|context| context.program.image == image)
                        .map(|context| context.program.clone())
                })
            })
    }

    /// Returns `true` if the project can accept an edit now.
    fn ready(self) -> bool {
        self.source_open()
            && crate::project::knowledge::ready(&self.image())
            && self.baseline().is_some()
    }

    /// Shows the current layout of the project after another window or undo changed it.
    fn refresh(self) {
        if self.busy.get_untracked() || self.editor.editing_untracked() {
            return;
        }
        let Some(document) = self.document() else {
            return;
        };
        if document.revision() == self.revision.get_value() {
            return;
        }
        let Some(baseline) = self.baseline_untracked() else {
            return;
        };
        self.revision.set_value(document.revision());
        match document.memory_layout(&baseline) {
            Ok(layout) => self.editor.set_layout(
                layout
                    .cloned()
                    .unwrap_or_else(|| Layout::from_program(&baseline)),
            ),
            Err(error) => self.editor.show_error(Some(error)),
        }
    }

    /// Saves a layout to the project, or restores the layout of the loader if `layout` is `None`.
    fn commit(self, layout: Option<Layout>) {
        if self.busy.get_untracked() {
            return;
        }
        let image = self.image();
        let open = self.source_open_untracked();
        let (Some(baseline), true) = (self.baseline_untracked(), open) else {
            self.editor
                .finished(Err("Reopen the program to edit its memory regions.".into()));
            return;
        };
        let Some(document) = self.document() else {
            return;
        };
        let revision = self.revision.get_value();
        if let Err(error) = crate::project::knowledge::require_revision(&image, revision) {
            self.editor.finished(Err(error));
            return;
        }
        self.busy.set(true);
        let source = self.source.get_value();
        let edit = crate::project::knowledge::edit(&image, move || {
            document.edit_memory_layout(revision, &baseline, source.as_deref(), layout)
        });
        spawn_local(async move {
            let result = edit.await;
            if self.busy.try_get_untracked().is_none() {
                return;
            }
            self.busy.set(false);
            self.refresh();
            self.editor.finished(result);
        });
    }

    /// Opens a file picker, embeds the chosen file in the project, and offers it.
    fn add_file(self) {
        let image = self.image();
        if self.busy.get_untracked() || !crate::project::knowledge::ready_untracked(&image) {
            return;
        }
        spawn_local(async move {
            let picked = pick_file(PickFile {
                title: "Add file".into(),
                ..PickFile::default()
            })
            .await;
            let Some(path) = picked.into_iter().next() else {
                return;
            };
            if self.busy.try_get_untracked() != Some(false) {
                return;
            }
            self.embed(path);
        });
    }

    fn embed(self, path: PathBuf) {
        let image = self.image();
        let Some(document) = self.document() else {
            return;
        };
        if !crate::project::knowledge::ready_untracked(&image) {
            return;
        }
        self.busy.set(true);
        let before = document.revision();
        let edit = crate::project::knowledge::edit(&image, move || {
            let (document, added) = kirin_app::project::add_source(&document, &path)?;
            let document = Arc::new(document);
            Ok((Arc::clone(&document), (document, added)))
        });
        spawn_local(async move {
            let result = edit.await;
            if self.busy.try_get_untracked().is_none() {
                return;
            }
            self.busy.set(false);
            match result {
                Ok((document, added)) => {
                    let program = self.context.with_value(|c| c.program.clone());
                    // Adding a file leaves the layout as it was, so the page does not reload it.
                    if self.revision.get_value() == before {
                        self.revision.set_value(document.revision());
                    }
                    self.editor.show_error(None);
                    self.editor
                        .set_files(files(&document, &program), Some(added.id));
                }
                Err(error) => self.editor.show_error(Some(error)),
            }
        });
    }

    /// Undoes the last edit of the project.
    fn undo(self) {
        self.context.with_value(crate::project::knowledge::undo);
    }
}

#[component]
fn MemoryWindow(manager: Manager, title: String) -> impl IntoView {
    crate::widgets::controls::install();
    install_stylesheet("kirin-memory-regions", include_str!("memory_regions.css"));
    let app = App::get();
    let editor = manager.editor;
    let image = manager.image();
    EDITORS.with(|e| e.borrow_mut().insert(image.clone(), editor));
    {
        let image = image.clone();
        on_cleanup_local(move || {
            let _ = EDITORS.try_with(|e| e.borrow_mut().remove(&image));
        });
    }
    let ready = Memo::new(move |_| manager.ready());
    let state = RenderEffect::new(move |_| {
        editor.set_state(ready.get(), manager.busy.get());
    });
    // The page is reloaded when another window or an undo changes the layout.
    let follow = RenderEffect::new(move |_| {
        app.hub.projects.track();
        app.hub.baselines.track();
        app.hub.contexts.track();
        manager.refresh();
    });
    on_cleanup_local(move || {
        drop(state);
        drop(follow);
    });
    let document = move || app.hub.knowledge(&manager.image());
    let customized = move || {
        let program = manager.context.with_value(|c| c.program.clone());
        document().is_some_and(|d| d.memory_layout(&program).ok().flatten().is_some())
    };
    let undo_label = move || document().and_then(|d| d.undo_label().map(str::to_owned));
    let locked = move || !ready.get() || manager.busy.get() || editor.editing();
    // Focus starts in the window so that Escape reaches it.
    let root = NodeRef::new();
    let focus = RenderEffect::new(move |_| {
        if root.get().is_some() {
            root.focus();
        }
    });
    on_cleanup_local(move || drop(focus));
    let window = use_window();
    let close = window.clone();
    let close_button = window.clone();
    view! {
        WindowFrame {
            column(
                class = "kirin-window__body",
                node_ref = root,
                tabindex = {Focus::Programmatic},
                on:key_down = move |ev| {
                    if matches!(ev.key, Key::Named(NamedKey::Escape)) {
                        ev.prevent_default();
                        if editor.editing_untracked() {
                            editor.cancel();
                            manager.refresh();
                        } else {
                            close.close();
                        }
                    }
                }
            ) {
                WindowBar(title = title, on_close = UnsyncCallback::new(move |()| close_button.close()))
                RegionEditorView(editor = editor)
                row(class = "kirin-memory__foot") {
                    Tip(text = "Discard all region edits for this program") {
                        Button(
                            variant = ButtonVariant::Ghost,
                            disabled = Signal::derive_local(move || locked() || !customized()),
                            on:click = move |_| manager.commit(None)
                        ) {"Restore loader layout"}
                    }
                    Tip(text = Signal::derive_local(move || undo_label().map(|l| format!("Undo {}", l.to_lowercase())).unwrap_or_default())) {
                        Button(
                            variant = ButtonVariant::Ghost,
                            disabled = Signal::derive_local(move || locked() || undo_label().is_none()),
                            on:click = move |_| manager.undo()
                        ) {
                            Icon(icon = icons::UNDO)
                            "Undo"
                        }
                    }
                    box(class = "kirin-spacer") {}
                    text(class = "kirin-hint") {{move || if manager.busy.get() {
                        "Saving…"
                    } else {
                        "Edits are saved to the project. The file is never changed."
                    }}}
                }
            }
        }
    }
}
