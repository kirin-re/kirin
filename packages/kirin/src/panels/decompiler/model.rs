//! Decompiler panel model.
//!
//! The decompiler panel keeps its state in a model, which is kept when the view is unmounted and
//! mounted again.
//!
//! The model belongs to the reactive owner of the panel, which
//! [`crate::state::panels::Panels::insert`] creates. Its effects follow the bound program view and
//! decompile the function at the cursor. The view only displays the model and turns input into
//! calls on it.

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use crate::state::App;
use crate::state::hub::WindowKey;
use kirin_app::context::{BoundContext, ProgramContext};
use kirin_app::decompile::{DecompileRequest, Inputs};
use kirin_app::navigation::{Binding, PanelId};
use kirin_core::decompiler::DecompilerOutput;
use kirin_core::decompiler::identifiers::LocalField;
use zgui::prelude::*;
use zgui::reactive::{Owner, RenderEffect};
use zgui_editor::{Document, EditorHandle};

use crate::panels::decompiler::editing::EditState;
use crate::panels::decompiler::editor_document::Accepted;
use crate::panels::decompiler::reference_navigation::Links;
use crate::panels::decompiler::semantic_style::Span;
use crate::panels::decompiler::status::Status;
use crate::panels::decompiler::suggested_types;
use crate::panels::decompiler::type_completion::{Completion, Scope};

/// Bounds of the decompiler zoom as a factor of the code size.
pub(crate) const ZOOM: std::ops::RangeInclusive<f32> = 0.6..=3.0;

/// Size of the code text in CSS pixels at 100 % zoom.
pub(crate) const CODE_SIZE: f32 = 13.0;

/// Key of the decompilation of a function: its image, program revision, and start address.
pub(crate) type Key = (String, u64, u64);

/// Bookkeeping that listeners and effects read and write, and that no view displays.
#[derive(Default)]
pub(crate) struct Inner {
    /// Knowledge revision that the shown result reflects.
    pub annotation_revision: Option<u64>,
    /// Inputs that the shown (or pending) decompilation read from its program.
    pub inputs: Option<Inputs>,
    /// Decompile request in progress. It is cancelled when the target changes.
    pub request: Option<DecompileRequest>,
    /// Cached check of whether the bytes at the cursor are unclassified, keyed by the location and
    /// by the program and knowledge revisions.
    pub unclassified: Option<(kirin_core::Location, u64, u64, bool)>,
    /// Program view selection last synced into the editor. Its elements are the source panel, the
    /// selection, and the panel that owns the selection, if any.
    pub synced_selection: Option<(PanelId, kirin_core::Selection, Option<PanelId>)>,
    /// Editor text that the panel last accepted.
    pub accepted: Accepted,
    /// Links that Ctrl+click follows, cached for each result.
    pub links: Links,
    /// Suggested types for the shown result.
    pub suggested: suggested_types::Cache,
    /// Source that the decompiler followed before its last refresh.
    pub previous_source: Option<PanelId>,
    /// Refresh count that the refresh effect last handled.
    pub retry_seen: u64,
}

/// Model of one decompiler panel.
///
/// Its signals and effects live as long as the panel, not as long as its view. The text of the
/// editor, the open draft, and the decompilation are therefore kept when the dock mounts a new
/// view.
#[derive(Clone, Copy)]
pub struct Decompiler {
    /// ID of the panel. Drafts, activity, and selection ownership are recorded under it.
    pub id: PanelId,
    /// Reactive owner under which [`Self::spawn`] runs futures.
    pub(crate) owner: StoredValue<Owner, LocalStorage>,
    /// Main window that contains the panel, or `None` until it is placed.
    pub(crate) window: RwSignal<Option<WindowKey>, LocalStorage>,
    /// Program view that the panel follows, or the snapshot to which it is pinned. The layout saves
    /// it.
    pub(crate) binding: RwSignal<Binding, LocalStorage>,
    bound: StoredValue<BoundContext, LocalStorage>,
    /// Context of the followed program view. It is kept after that view closes.
    pub(crate) context: RwSignal<Option<ProgramContext>, LocalStorage>,
    /// If true, the program view that the panel followed has closed.
    pub(crate) source_closed: RwSignal<bool, LocalStorage>,
    /// Zoom of the code text as a factor of the code size. The layout saves it.
    pub(crate) zoom: RwSignal<f32, LocalStorage>,
    /// Output that the editor shows, as the display step produced it.
    pub(crate) result: RwSignal<Option<Arc<DecompilerOutput>>, LocalStorage>,
    /// Same function before user annotations are applied. Local identities are resolved against it.
    pub(crate) baseline: RwSignal<Option<Arc<DecompilerOutput>>, LocalStorage>,
    /// Key of the function being decompiled, or of the function last decompiled.
    pub(crate) key: RwSignal<Option<Key>, LocalStorage>,
    /// Code outside every function that a preview shows read-only. It is `None` if the result is
    /// not a preview.
    pub(crate) preview: RwSignal<Option<Range<u64>>, LocalStorage>,
    /// Reason why the panel shows no decompilation, or `None` if it shows one.
    pub(crate) status: RwSignal<Option<Status>, LocalStorage>,
    /// If true, a decompile or a save is running.
    pub(crate) pending: RwSignal<bool, LocalStorage>,
    /// If true, the shown result belongs to the current key.
    pub(crate) valid: RwSignal<bool, LocalStorage>,
    /// Counter increased with every new target. Menu actions and results for an older target are
    /// dropped.
    pub(crate) generation: RwSignal<u64, LocalStorage>,
    /// If true, a knowledge edit is being saved.
    pub(crate) saving: RwSignal<bool, LocalStorage>,
    pub(crate) edit: RwSignal<Option<EditState>, LocalStorage>,
    /// Error that the open draft shows (e.g. a refused save).
    pub(crate) edit_error: RwSignal<Option<String>, LocalStorage>,
    pub(crate) warnings_open: RwSignal<bool, LocalStorage>,
    /// Local name fields of the shown result.
    pub(crate) fields: RwSignal<Arc<Vec<LocalField>>, LocalStorage>,
    /// Resolved identifiers, coloured over the syntax highlighting.
    pub(crate) spans: RwSignal<Arc<Vec<Span>>, LocalStorage>,
    /// Text buffer of the editor. It is kept across mounts so that the text remains after a
    /// remount.
    pub(crate) document: StoredValue<Document, LocalStorage>,
    /// Editor of the mounted view.
    pub(crate) editor: RwSignal<Option<EditorHandle>, LocalStorage>,
    /// Counter increased whenever the text of the editor changes so that marks are laid out again.
    pub(crate) text_version: RwSignal<u64, LocalStorage>,
    /// Selection of the editor as the panel last saw it, as a byte range. The head is at the end of
    /// the range unless `reversed` is true.
    pub(crate) selection: RwSignal<(Range<usize>, bool), LocalStorage>,
    /// Controls whether the editor has keyboard focus.
    pub(crate) focused: RwSignal<bool, LocalStorage>,
    /// Link under the pointer while Ctrl is held.
    pub(crate) hovered: RwSignal<Option<kirin_app::decompile::references::Reference>, LocalStorage>,
    /// Controls whether the find bar is open.
    pub(crate) search_open: RwSignal<bool, LocalStorage>,
    /// Text that find searches for.
    pub(crate) search_query: RwSignal<String, LocalStorage>,
    /// Byte offset where the context menu was opened.
    pub(crate) menu_offset: RwSignal<Option<usize>, LocalStorage>,
    /// Type names offered under the caret in a declaration draft.
    pub(crate) completion: RwSignal<Option<Completion>, LocalStorage>,
    /// Window in which the view was last mounted. Toasts and forms use it.
    pub(crate) here: StoredValue<Option<WindowHandle>, LocalStorage>,
    /// Scope that type completion in declaration drafts reads.
    pub(crate) type_scope: StoredValue<Scope, LocalStorage>,
    /// Number of Refresh requests. Each increase makes the refresh effect decompile again, even
    /// when nothing changed.
    pub(crate) retry: RwSignal<u64, LocalStorage>,
    /// If true, the panel writes the text of the editor itself. The editor reports those writes as
    /// edits, which the panel must not treat as typing.
    pub(crate) writing: StoredValue<Rc<Cell<bool>>, LocalStorage>,
    pub(crate) inner: StoredValue<Inner, LocalStorage>,
}

impl Decompiler {
    /// Creates a decompiler that follows `binding` and starts its effects.
    ///
    /// Call this under the owner of the panel, because the model reads its reactive owner from the
    /// current one.
    pub fn new(id: PanelId, binding: Binding, zoom: f32) -> Self {
        let model = Self {
            id,
            owner: StoredValue::new_local(Owner::current().expect("a panel model has an owner")),
            window: RwSignal::new_local(None),
            binding: RwSignal::new_local(binding.clone()),
            bound: StoredValue::new_local(BoundContext {
                binding,
                ..Default::default()
            }),
            context: RwSignal::new_local(None),
            source_closed: RwSignal::new_local(false),
            zoom: RwSignal::new_local(zoom.clamp(*ZOOM.start(), *ZOOM.end())),
            result: RwSignal::new_local(None),
            baseline: RwSignal::new_local(None),
            key: RwSignal::new_local(None),
            preview: RwSignal::new_local(None),
            status: RwSignal::new_local(Some(Status::NoFunction)),
            pending: RwSignal::new_local(false),
            valid: RwSignal::new_local(false),
            generation: RwSignal::new_local(0),
            saving: RwSignal::new_local(false),
            edit: RwSignal::new_local(None),
            edit_error: RwSignal::new_local(None),
            warnings_open: RwSignal::new_local(false),
            fields: RwSignal::new_local(Arc::new(Vec::new())),
            spans: RwSignal::new_local(Arc::new(Vec::new())),
            document: StoredValue::new_local(Document::new("")),
            editor: RwSignal::new_local(None),
            text_version: RwSignal::new_local(0),
            selection: RwSignal::new_local((0..0, false)),
            focused: RwSignal::new_local(false),
            hovered: RwSignal::new_local(None),
            search_open: RwSignal::new_local(false),
            search_query: RwSignal::new_local(String::new()),
            menu_offset: RwSignal::new_local(None),
            completion: RwSignal::new_local(None),
            here: StoredValue::new_local(None),
            type_scope: StoredValue::new_local(Scope::default()),
            retry: RwSignal::new_local(0),
            writing: StoredValue::new_local(Rc::new(Cell::new(false))),
            inner: StoredValue::new_local(Inner::default()),
        };
        model.start();
        model
    }

    /// Restores a decompiler from the value that [`Self::save`] returned.
    ///
    /// If the saved binding does not parse, the panel follows the active view. A missing zoom is
    /// read as 1.0.
    pub fn restore(id: PanelId, value: &serde_json::Value) -> Self {
        let binding =
            serde_json::from_value(value["binding"].clone()).unwrap_or(Binding::FollowActive);
        let zoom = value["zoom"].as_f64().map_or(1.0, |zoom| zoom as f32);
        Self::new(id, binding, zoom)
    }

    /// Returns the binding and zoom that the session saves for this panel.
    ///
    /// The read is tracked, so the session saves again when either changes.
    pub fn save(self) -> serde_json::Value {
        serde_json::json!({
            "version": 1,
            "binding": self.binding.get(),
            "zoom": self.zoom.get(),
        })
    }

    /// Starts the effects that follow the bound program view.
    fn start(self) {
        let app = App::get();
        let follow = RenderEffect::new(move |_| self.refresh());
        let sync = RenderEffect::new(move |_| self.sync_from_program());
        let activity = RenderEffect::new(move |_| self.publish_draft());
        on_cleanup_local(move || {
            drop((follow, sync, activity));
            app.hub.annotation_drafts.update(|drafts| {
                drafts.remove(&self.id);
            });
            app.hub.set_activity(self.id, None);
            if let Some(request) = self
                .inner
                .try_update_value(|inner| inner.request.take())
                .flatten()
            {
                request.cancel();
            }
        });
    }

    /// Runs `future` for as long as the panel exists.
    pub(crate) fn spawn(self, future: impl std::future::Future<Output = ()> + 'static) {
        self.owner.with_value(|owner| {
            owner.with(|| {
                spawn_local(future);
            })
        });
    }

    /// Records the main window that the panel was added to or moved to.
    pub fn place(self, window: WindowKey) {
        self.window.set(Some(window));
    }

    /// Returns the tab title.
    pub fn title(self) -> String {
        self.result.with(|result| match result {
            Some(result) => format!("Decompiler: {}", result.name),
            None => "Decompiler".into(),
        })
    }

    /// Starts or stops following the program view. Follow and Unfollow program view call this.
    pub(crate) fn set_linked(self, linked: bool) {
        let binding = self.bound.try_update_value(|bound| {
            bound.set_linked(linked);
            bound.binding.clone()
        });
        if let Some(binding) = binding {
            self.binding.set(binding);
        }
    }

    /// Returns the state that the Follow and Unfollow controls show.
    pub(crate) fn source_state(self) -> crate::widgets::source_menu::SourceState {
        crate::widgets::source_menu::SourceState {
            pinned: self.binding.with(|b| matches!(b, Binding::Pinned { .. })),
            retained: self
                .context
                .with(|c| c.as_ref().map(|c| (c.program.name.clone(), c.address()))),
            source_closed: self.source_closed.get(),
        }
    }

    /// Applies the Follow or Unfollow mode chosen in the source controls.
    pub(crate) fn change_source(self, mode: crate::widgets::source_menu::SourceMode) {
        self.set_linked(mode == crate::widgets::source_menu::SourceMode::Linked);
    }

    /// Runs `read` on the bound context, which the refresh effect updates.
    pub(crate) fn with_bound<T>(self, read: impl FnOnce(&mut BoundContext) -> T) -> Option<T> {
        self.bound.try_update_value(read)
    }

    /// Returns the file that the engine reads for the followed program view, or `None` until it is
    /// known.
    pub(crate) fn source(self) -> Option<std::path::PathBuf> {
        let context = self
            .context
            .with_untracked(|c| c.as_ref().map(|c| c.source))?;
        crate::panels::program::source(context)
    }

    /// Returns `true` if the text can be edited. That needs a current result that is not a preview.
    pub(crate) fn editable(self) -> bool {
        self.is_current() && self.preview.with(Option::is_none)
    }

    /// Returns `true` if the shown result belongs to the current function and nothing is pending.
    pub(crate) fn is_current(self) -> bool {
        let valid = self.valid.get() && !self.pending.get();
        let key = self.key.get();
        valid
            && self.result.with(|result| {
                self.baseline
                    .with(|baseline| current(result.as_deref(), baseline.as_deref(), key.as_ref()))
            })
    }

    /// Returns the same result as [`Self::is_current`] without tracking. Listeners use it.
    pub(crate) fn current_untracked(self) -> bool {
        let valid = self.valid.get_untracked() && !self.pending.get_untracked();
        let key = self.key.get_untracked();
        valid
            && self.result.with_untracked(|result| {
                self.baseline.with_untracked(|baseline| {
                    current(result.as_deref(), baseline.as_deref(), key.as_ref())
                })
            })
    }

    /// Returns the same result as [`Self::editable`] without tracking. Listeners use it.
    pub(crate) fn editable_untracked(self) -> bool {
        self.current_untracked() && self.preview.with_untracked(Option::is_none)
    }

    /// Returns `true` if the panel is pinned to a snapshot instead of following a view. This read
    /// is not tracked.
    pub(crate) fn pinned(self) -> bool {
        self.binding
            .with_untracked(|binding| matches!(binding, Binding::Pinned { .. }))
    }

    /// Returns the name of the shown function.
    pub(crate) fn function_name(self) -> Option<String> {
        let (_, _, address) = self.key.get()?;
        self.context
            .with(|context| Some(context.as_ref()?.program.function_at(address)?.name.clone()))
    }

    /// Records an open draft in the hub so that views cannot be discarded in the meantime.
    fn publish_draft(self) {
        let app = App::get();
        let open = self.edit.with(Option::is_some);
        let recorded = app
            .hub
            .annotation_drafts
            .with_untracked(|drafts| drafts.contains(&self.id));
        if open != recorded {
            app.hub.annotation_drafts.update(|drafts| {
                if open {
                    drafts.insert(self.id);
                } else {
                    drafts.remove(&self.id);
                }
            });
        }
    }

    /// Returns the current text of the editor.
    pub(crate) fn text(self) -> String {
        self.document.with_value(Document::text)
    }

    /// Replaces the text of the editor with `text`, places `selection`, and keeps the scroll.
    pub(crate) fn show_text(self, text: &str, selection: Range<usize>, reversed: bool) {
        let handle = self.editor.get_untracked();
        let scroll = handle.as_ref().map(|h| h.scroll_state().get_untracked());
        let writing = self.writing.get_value();
        writing.set(true);
        self.document.with_value(|document| {
            if document.text() != text {
                let length = document.len_bytes();
                document.write(vec![(0..length, text.to_owned())]);
            }
        });
        writing.set(false);
        self.selection.set((selection.clone(), reversed));
        if let Some(handle) = handle {
            crate::panels::decompiler::view::code::place_selection(
                &handle, &writing, selection, reversed,
            );
            if let Some(scroll) = scroll {
                handle.command(zgui_editor::Command::Scroll(
                    zgui_editor::ScrollCmd::ToExact {
                        line: scroll.target_line,
                        x_px: scroll.x_px,
                    },
                ));
            }
        }
        self.remember_text();
        self.text_version.update(|version| *version += 1);
    }

    /// Records the current text of the editor as accepted.
    pub(crate) fn remember_text(self) {
        let rope = self.document.with_value(Document::rope);
        self.inner
            .update_value(|inner| inner.accepted.record(&rope));
    }

    /// Places the caret or selection of the editor without changing the text, and focuses the
    /// editor if `focus` is true.
    pub(crate) fn select_text(self, selection: Range<usize>, reversed: bool, focus: bool) {
        self.selection.set((selection.clone(), reversed));
        if let Some(handle) = self.editor.get_untracked() {
            let writing = self.writing.get_value();
            crate::panels::decompiler::view::code::place_selection(
                &handle, &writing, selection, reversed,
            );
            if focus {
                handle.focus();
            }
        }
    }

    /// Returns the caret offset of the editor.
    pub(crate) fn cursor(self) -> usize {
        self.selection.with_untracked(
            |(range, reversed)| {
                if *reversed { range.start } else { range.end }
            },
        )
    }
}

/// Returns `true` if `result` is for the function, revision, and start address of `key`, and
/// `baseline` describes the same function and revision.
fn current(
    result: Option<&DecompilerOutput>,
    baseline: Option<&DecompilerOutput>,
    key: Option<&Key>,
) -> bool {
    let (Some(result), Some(baseline), Some(key)) = (result, baseline, key) else {
        return false;
    };
    result.function == baseline.function
        && result.revision == baseline.revision
        && key.0 == result.function.image
        && key.1 == result.revision
        && key.2 == result.function.virtual_address
}
