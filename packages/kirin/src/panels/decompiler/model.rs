//! The decompiler panel's model, which keeps everything the panel needs while its view is unmounted
//! and mounted again.
//!
//! The model lives under the panel's own reactive owner, created by
//! [`crate::state::panels::Panels::insert`]. Its effects follow the bound program view and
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

/// Decompiler zoom bounds, as a factor of the code size.
pub(crate) const ZOOM: std::ops::RangeInclusive<f32> = 0.6..=3.0;

/// Size of the code text in CSS pixels at 100 % zoom.
pub(crate) const CODE_SIZE: f32 = 13.0;

/// The key of a function's decompilation: its image, the program revision and its start.
pub(crate) type Key = (String, u64, u64);

/// The model's plain bookkeeping: read and written from listeners and effects, never shown.
#[derive(Default)]
pub(crate) struct Inner {
    /// The knowledge revision the shown result was made with.
    pub annotation_revision: Option<u64>,
    /// The inputs the shown (or pending) decompilation read from its program.
    pub inputs: Option<Inputs>,
    /// The request running, cancelled when the target changes.
    pub request: Option<DecompileRequest>,
    /// The location and revisions of the selected bytes, and whether they were undefined.
    pub unclassified: Option<(kirin_core::Location, u64, u64, bool)>,
    /// The program selection last shown in the editor, with its owner.
    pub synced_selection: Option<(PanelId, kirin_core::Selection, Option<PanelId>)>,
    /// The last editor text the panel accepted.
    pub accepted: Accepted,
    /// The links a Ctrl+click follows, cached per result.
    pub links: Links,
    pub suggested: suggested_types::Cache,
    /// The source the decompiler followed before its last refresh.
    pub previous_source: Option<PanelId>,
    /// The Refresh count last acted on.
    pub retry_seen: u64,
}

#[derive(Clone, Copy)]
pub struct Decompiler {
    /// The panel, which is also what drafts, activity and selection ownership are recorded by.
    pub id: PanelId,
    pub(crate) owner: StoredValue<Owner, LocalStorage>,
    /// The main window the panel is in, once placed.
    pub(crate) window: RwSignal<Option<WindowKey>, LocalStorage>,
    /// The program view followed, or the snapshot pinned. Saved with the layout.
    pub(crate) binding: RwSignal<Binding, LocalStorage>,
    bound: StoredValue<BoundContext, LocalStorage>,
    /// Context of the followed program view. It is kept after the view closes.
    pub(crate) context: RwSignal<Option<ProgramContext>, LocalStorage>,
    pub(crate) source_closed: RwSignal<bool, LocalStorage>,
    /// Size of the code text relative to the theme's size. It is saved with the layout.
    pub(crate) zoom: RwSignal<f32, LocalStorage>,
    /// The result the editor shows, as the display step made it.
    pub(crate) result: RwSignal<Option<Arc<DecompilerOutput>>, LocalStorage>,
    /// The same function before user annotations, which local identities resolve against.
    pub(crate) baseline: RwSignal<Option<Arc<DecompilerOutput>>, LocalStorage>,
    /// The key of the function being (or last) decompiled.
    pub(crate) key: RwSignal<Option<Key>, LocalStorage>,
    /// The code outside every function shown read-only, when the result is a preview.
    pub(crate) preview: RwSignal<Option<Range<u64>>, LocalStorage>,
    pub(crate) status: RwSignal<Option<Status>, LocalStorage>,
    /// True while a decompile or a save is running.
    pub(crate) pending: RwSignal<bool, LocalStorage>,
    /// The result belongs to the current key.
    pub(crate) valid: RwSignal<bool, LocalStorage>,
    /// Bumped with every new target, so menu actions and results for an old one are dropped.
    pub(crate) generation: RwSignal<u64, LocalStorage>,
    pub(crate) saving: RwSignal<bool, LocalStorage>,
    pub(crate) edit: RwSignal<Option<EditState>, LocalStorage>,
    pub(crate) edit_error: RwSignal<Option<String>, LocalStorage>,
    pub(crate) warnings_open: RwSignal<bool, LocalStorage>,
    /// The shown result's local name fields.
    pub(crate) fields: RwSignal<Arc<Vec<LocalField>>, LocalStorage>,
    /// Resolved identifiers, coloured over the syntax highlighting.
    pub(crate) spans: RwSignal<Arc<Vec<Span>>, LocalStorage>,
    /// The editor's buffer, kept across mounts.
    pub(crate) document: StoredValue<Document, LocalStorage>,
    /// The mounted view's editor.
    pub(crate) editor: RwSignal<Option<EditorHandle>, LocalStorage>,
    /// Moves whenever the editor's text changes, so marks are laid again.
    pub(crate) text_version: RwSignal<u64, LocalStorage>,
    /// The editor's selection as the panel last saw it (byte range, head at `end` unless
    /// `reversed`).
    pub(crate) selection: RwSignal<(Range<usize>, bool), LocalStorage>,
    /// Controls whether the editor holds the keyboard.
    pub(crate) focused: RwSignal<bool, LocalStorage>,
    /// The link under the pointer while Ctrl is held.
    pub(crate) hovered: RwSignal<Option<kirin_app::decompile::references::Reference>, LocalStorage>,
    /// Find in the code: open, and what is searched for.
    pub(crate) search_open: RwSignal<bool, LocalStorage>,
    pub(crate) search_query: RwSignal<String, LocalStorage>,
    /// The offset a context menu was asked for at.
    pub(crate) menu_offset: RwSignal<Option<usize>, LocalStorage>,
    /// Type names offered under the caret in a declaration draft.
    pub(crate) completion: RwSignal<Option<Completion>, LocalStorage>,
    /// The window the view was last mounted in, for toasts and forms.
    pub(crate) here: StoredValue<Option<WindowHandle>, LocalStorage>,
    /// The scope that type completion in declaration drafts reads.
    pub(crate) type_scope: StoredValue<Scope, LocalStorage>,
    /// Asks the following effect to decompile again even when nothing changed.
    pub(crate) retry: RwSignal<u64, LocalStorage>,
    /// Set while the panel writes the editor's text itself, so the edit it reports is not taken
    /// for typing.
    pub(crate) writing: StoredValue<Rc<Cell<bool>>, LocalStorage>,
    pub(crate) inner: StoredValue<Inner, LocalStorage>,
}

impl Decompiler {
    /// Creates a decompiler following `binding`. Call it under the panel's own owner.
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

    /// Restores a decompiler from what [`Self::save`] wrote.
    pub fn restore(id: PanelId, value: &serde_json::Value) -> Self {
        let binding =
            serde_json::from_value(value["binding"].clone()).unwrap_or(Binding::FollowActive);
        let zoom = value["zoom"].as_f64().map_or(1.0, |zoom| zoom as f32);
        Self::new(id, binding, zoom)
    }

    /// Returns the binding and the zoom that the session keeps.
    ///
    /// Tracked, so the session is saved again when either changes.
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
        let follow = RenderEffect::new(move |_| self.refresh(app));
        let sync = RenderEffect::new(move |_| self.sync_from_program(app));
        let activity = RenderEffect::new(move |_| self.publish_draft(app));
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

    /// Records that the panel was added to, or moved to, main window `window`.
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

    /// Sets Follow or Unfollow, as the source controls ask.
    pub(crate) fn change_source(self, mode: crate::widgets::source_menu::SourceMode) {
        self.set_linked(mode == crate::widgets::source_menu::SourceMode::Linked);
    }

    /// Runs `read` on the bound context, as the following effect left it.
    pub(crate) fn with_bound<T>(self, read: impl FnOnce(&mut BoundContext) -> T) -> Option<T> {
        self.bound.try_update_value(read)
    }

    /// Returns the file the engine reads for the followed program view, once known.
    pub(crate) fn source(self) -> Option<std::path::PathBuf> {
        let context = self
            .context
            .with_untracked(|c| c.as_ref().map(|c| c.source))?;
        crate::panels::program::source(App::get(), context)
    }

    /// Returns true if the text can be edited, which needs a current function that is not a
    /// preview.
    pub(crate) fn editable(self) -> bool {
        self.is_current() && self.preview.with(Option::is_none)
    }

    /// Returns true if the shown result belongs to the current function and nothing is pending.
    pub(crate) fn is_current(self) -> bool {
        let valid = self.valid.get() && !self.pending.get();
        let key = self.key.get();
        valid
            && self.result.with(|result| {
                self.baseline
                    .with(|baseline| current(result.as_deref(), baseline.as_deref(), key.as_ref()))
            })
    }

    /// Returns the same answer as [`Self::is_current`] without tracking, for listeners.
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

    /// Returns the same answer as [`Self::editable`] without tracking, for listeners.
    pub(crate) fn editable_untracked(self) -> bool {
        self.current_untracked() && self.preview.with_untracked(Option::is_none)
    }

    /// Returns true if the panel is pinned to a snapshot instead of following a view. This read is
    /// not tracked.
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

    /// Records an open draft in the hub, so views cannot be discarded meanwhile.
    fn publish_draft(self, app: App) {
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

    /// Returns the editor's current text.
    pub(crate) fn text(self) -> String {
        self.document.with_value(Document::text)
    }

    /// Replaces the editor's text with `text`, placing `selection` and keeping the scroll.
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

    /// Notes the editor's text as the one the panel accepted.
    pub(crate) fn remember_text(self) {
        let rope = self.document.with_value(Document::rope);
        self.inner
            .update_value(|inner| inner.accepted.record(&rope));
    }

    /// Places the editor's caret or selection without changing the text.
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

    /// Returns the editor's caret offset.
    pub(crate) fn cursor(self) -> usize {
        self.selection.with_untracked(
            |(range, reversed)| {
                if *reversed { range.start } else { range.end }
            },
        )
    }
}

/// Returns true if `result` is current: it matches its baseline and the key being shown.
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
