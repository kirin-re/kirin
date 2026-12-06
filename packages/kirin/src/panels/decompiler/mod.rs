//! Dock panel that shows the decompiled code for the selected function.
//!
//! The panel follows the selection in a program view, decompiles in the background,
//! and lets the user rename, retype and comment directly in the code.

mod editing;
mod editor_document;
mod identifier_menu;
mod output_language;
mod reference_navigation;
mod semantic_style;
mod structure_from_uses;
mod suggested_types;
mod type_completion;

use crate::panel_hub;
use crate::widgets::form_popover;
use crate::widgets::panel_state::{self, Tone};
use gpui_kit::component::{
    ActiveTheme, Disableable, Icon, IconName, Selectable, Sizable,
    button::{Button, ButtonVariants},
    dock::{BasePanel, Panel, PanelEvent, PanelInfo, PanelState},
    input::{Editor, EditorState, TextDecoration, TextDecorationCollection},
    menu::{DropdownMenu, PopupMenuItem},
    popover::Popover,
    toolbar::Toolbar,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use kirin_app::keybindings::COMMAND_KEY;
use kirin_app::{context::BoundContext, decompile::DecompileRequest, navigation::Binding};
use kirin_core::decompiler::DecompilerOutput;

actions!(decompiler, [ZoomIn, ZoomOut, ResetZoom]);

pub(crate) fn init(cx: &mut App) {
    use crate::keybindings::fixed;
    let keys = [
        fixed(
            "secondary-shift-z",
            gpui_kit::component::input::Redo,
            Some("Decompiler"),
            cx,
        ),
        fixed("secondary-+", ZoomIn, Some("Decompiler"), cx),
        fixed("secondary-=", ZoomIn, Some("Decompiler"), cx),
        fixed("secondary--", ZoomOut, Some("Decompiler"), cx),
        fixed("secondary-0", ResetZoom, Some("Decompiler"), cx),
    ];
    cx.bind_keys(keys);
}

/// Line height of the GPUI Kit editor relative to its text size.
///
/// Mirrors `gpui_component::input::editor::EDITOR_LINE_HEIGHT`, which is private.
const EDITOR_LINE_HEIGHT: f32 = 1.5;

/// Decompiler zoom bounds, as a factor of the theme code size.
const ZOOM: std::ops::RangeInclusive<f32> = 0.6..=3.0;

/// Publishes the prototype of `result` as the function heading shown in the listing.
fn publish_signature(result: &DecompilerOutput, cx: &mut App) {
    let Some(signature) = kirin_app::decompile::signature(&result.code) else {
        return;
    };
    let key = (
        result.function.image.clone(),
        result.function.virtual_address,
    );
    crate::panel_hub::hub(cx).update(cx, |hub, cx| {
        if hub.signatures.get(&key) != Some(&signature) {
            hub.signatures.insert(key, signature);
            cx.notify();
        }
    });
}

/// Panel showing the decompiled form of the active function.
pub struct DecompilerPanel {
    /// Editor subscriptions for the window that shows the panel.
    editor_watch: Vec<Subscription>,
    pinch: crate::widgets::pinch::Pinch,

    /// Editor scroll requested by a zoom that the editor has not laid out yet.
    ///
    /// Several wheel events can arrive before the next layout, and until then the
    /// editor still reports its previous offset.
    zoom_scroll: Option<Point<Pixels>>,

    /// Pointer x in the window during a zoom, and the code column under it.
    ///
    /// The column is measured in text sizes from the start of the text. Part of the
    /// gutter has a fixed width, so the predicted scroll drifts, and the next layout
    /// corrects it.
    zoom_anchor_x: Option<(Pixels, f32)>,
    semantic_spans: Vec<semantic_style::Span>,
    accepted_document: editor_document::Accepted,
    reference_navigation: reference_navigation::State,
    fields: Vec<kirin_app::decompile::fields::LocalField>,
    edit_state: Option<editing::EditState>,
    edit_error: Option<String>,
    saving: bool,
    id: u64,
    state: BoundContext,
    editor: Entity<EditorState>,
    decorations: TextDecorationCollection,
    semantic_decorations: TextDecorationCollection,
    semantic_cache: semantic_style::Cache,
    last_decorations: Option<Vec<TextDecoration>>,
    result: Option<DecompilerOutput>,
    baseline: Option<DecompilerOutput>,
    annotation_revision: Option<u64>,
    key: Option<(String, u64, u64)>,

    /// Program inputs read by the shown or pending decompilation.
    inputs: Option<kirin_app::decompile::Inputs>,
    pending: Option<DecompileRequest>,
    generation: u64,
    valid: bool,
    status: Option<Status>,

    /// Cached answer to whether the selected bytes are marked unclassified.
    ///
    /// Keyed by location, program revision and knowledge revision.
    unclassified: Option<(kirin_core::Location, u64, u64, bool)>,
    warnings_open: bool,

    /// Position of the last right-click, where forms from the identifier menu open.
    ///
    /// The editor leaves its caret in place on a right-click, so the caret cannot anchor them.
    menu_position: Option<Point<Pixels>>,
    synced_selection: Option<(u64, kirin_core::Selection, Option<u64>)>,
    last_text_selection: std::ops::Range<usize>,
    suggested: suggested_types::Cache,

    /// Code size as a factor of the theme code size, saved with the layout.
    zoom: f32,

    /// Scope read by type-name completion in declaration drafts.
    type_scope: type_completion::Shared,

    /// Address range of code outside every function, shown read-only as a preview.
    ///
    /// Set when the result comes from `decompile::preview` instead of a function.
    preview: Option<std::ops::Range<u64>>,
}
impl DecompilerPanel {
    fn remember_editor_text(&mut self, cx: &App) {
        self.accepted_document.record(self.editor.read(cx).text());
    }

    fn invalidate_decorations(&mut self) {
        self.semantic_cache.invalidate();
        self.last_decorations = None;
    }

    /// Returns the tab title, naming the shown function when there is one.
    pub fn tab_label(&self) -> String {
        match &self.result {
            Some(result) => format!("Decompiler: {}", result.name),
            None => "Decompiler".into(),
        }
    }

    /// Subscribes to edits and selection changes of the editor in `window`.
    ///
    /// The handlers read the focus of the window, so `on_added_to` subscribes again
    /// whenever the panel moves to another window.
    fn watch_editor(
        editor: &Entity<EditorState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Subscription> {
        let changes = cx.subscribe_in(
            editor,
            window,
            |this, editor, event: &gpui_kit::component::input::InputEvent, window, cx| {
                if matches!(event, gpui_kit::component::input::InputEvent::Change) {
                    this.invalidate_decorations();
                    let text = editor.read(cx).text().to_string();
                    let selection = editor.read(cx).selected_range();
                    let within_draft = this.edit_state.as_ref().is_none_or(|edit| {
                        edit.draft.contains_proposed_selection(&text, selection)
                    });

                    if !within_draft || !this.accept_edit(&text, cx) {
                        let previous = this
                            .edit_state
                            .as_ref()
                            .map(|edit| edit.draft.document())
                            .or_else(|| this.result.as_ref().map(|result| result.code.clone()))
                            .unwrap_or_default();
                        let offset = editor.read(cx).scroll_offset();
                        let mut position = this.last_text_selection.start.min(previous.len());

                        if let Some(edit) = &this.edit_state {
                            let field = edit.draft.range();
                            position = position.clamp(field.start, field.end);
                        }
                        while !previous.is_char_boundary(position) {
                            position -= 1;
                        }
                        this.last_text_selection = position..position;
                        editor.update(cx, |editor, cx| {
                            editor.set_value(previous, window, cx);
                            editor.set_selected_range(position..position, cx);
                            editor.set_scroll_offset(offset, cx);
                        });
                    }
                    this.remember_editor_text(cx);
                }
            },
        );
        let selections = cx.observe_in(editor, window, |this, editor, window, cx| {
            if !this.accepted_document.matches(editor.read(cx).text()) {
                return;
            }
            let text_selection = editor.read(cx).selected_range();
            let changed = text_selection != this.last_text_selection;
            this.last_text_selection = text_selection.clone();

            if changed
                && editor.focus_handle(cx).is_focused(window)
                && this.edit_state.as_ref().is_some_and(|edit| {
                    let field = edit.draft.range();
                    text_selection.start < field.start || text_selection.end > field.end
                })
            {
                this.commit_edit(window, cx);
            }
            if changed
                && this.edit_state.is_none()
                && editor.focus_handle(cx).is_focused(window)
                && this.is_current()
                && !this.state.source_closed
                && !matches!(this.state.binding, Binding::Pinned { .. })
            {
                let hub = panel_hub::hub(cx);
                let hub = hub.read(cx);

                // Resolve the context again, because a source may have changed since
                // the last render.
                this.state.refresh(
                    &hub.sources,
                    &hub.contexts,
                    crate::workspace::workspaces::id(window),
                );

                if let (Some(result), Some(context)) = (&this.result, &this.state.retained)
                    && result.function.image == context.program.image
                    && result.revision == context.program.revision
                    && kirin_app::decompile::function_for_address(
                        &context.program,
                        context.address(),
                        Some(result),
                        hub.selection_owners.get(&context.source) == Some(&this.id),
                    ) == Some(result.function.virtual_address)
                    && let Some(view) = hub
                        .views
                        .get(&context.source)
                        .and_then(|view| view.upgrade())
                {
                    let selection = kirin_app::decompile::selection_for_text(
                        result,
                        &context.program,
                        text_selection,
                    )
                    .unwrap_or_else(|| {
                        kirin_core::Selection::Object(context.program.location(context.address()))
                    });
                    this.synced_selection =
                        Some((context.source, selection.clone(), Some(this.id)));
                    view.update(cx, |view, cx| view.sync_selection(selection, this.id, cx));
                }
            }
            cx.notify();
        });
        vec![changes, selections]
    }

    /// Creates the panel with `binding` to the active program.
    pub fn new(binding: Binding, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&panel_hub::hub(cx), |_, _, cx| cx.notify())
            .detach();
        cx.on_release(|this, cx| {
            panel_hub::hub(cx).update(cx, |hub, cx| {
                hub.annotation_drafts.remove(&this.id);
                cx.notify();
            });
            panel_hub::activity(this.id, None, cx);

            if let Some(request) = this.pending.take() {
                request.cancel();
            }
        })
        .detach();
        let type_scope = type_completion::Shared::default();
        let editor = cx.new(|cx| {
            let mut editor = EditorState::new(window, cx)
                .replaceable(false)
                .language("c")
                .line_number(true)
                .soft_wrap(false);
            editor.lsp_mut().completion_provider = Some(std::rc::Rc::new(
                type_completion::Provider(type_scope.clone()),
            ));
            editor
        });
        let editor_watch = Self::watch_editor(&editor, window, cx);

        // GPUI Kit gives the first decoration collection precedence, so hover and
        // selection styles are created first to win over semantic colors.
        let decorations = editor.update(cx, |state, cx| {
            state.create_decorations_collection(vec![], cx)
        });
        let semantic_decorations = editor.update(cx, |state, cx| {
            state.create_decorations_collection(vec![], cx)
        });
        Self {
            editor_watch,
            pinch: Default::default(),
            zoom_scroll: None,
            zoom_anchor_x: None,
            semantic_spans: vec![],
            accepted_document: Default::default(),
            reference_navigation: reference_navigation::State::default(),
            suggested: Default::default(),
            zoom: 1.,
            type_scope,
            preview: None,
            fields: vec![],
            edit_state: None,
            edit_error: None,
            saving: false,
            id: kirin_app::identity::allocate(),
            state: BoundContext {
                binding,
                ..Default::default()
            },
            editor,
            decorations,
            semantic_decorations,
            semantic_cache: Default::default(),
            last_decorations: None,
            result: None,
            baseline: None,
            annotation_revision: None,
            key: None,
            inputs: None,
            pending: None,
            generation: 0,
            valid: false,
            warnings_open: false,
            menu_position: None,
            synced_selection: None,
            last_text_selection: 0..0,
            status: Some(Status::NoFunction),
            unclassified: None,
        }
    }

    /// Rebuilds a saved panel from its session state.
    pub fn restore(value: &serde_json::Value, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let binding =
            serde_json::from_value(value["binding"].clone()).unwrap_or(Binding::FollowActive);
        let mut panel = Self::new(binding, window, cx);
        panel.id = kirin_app::identity::restore(value["id"].as_u64());
        panel.zoom = value["zoom"]
            .as_f64()
            .map_or(1., |zoom| (zoom as f32).clamp(*ZOOM.start(), *ZOOM.end()));
        panel
    }

    //
    // MARK: Zoom
    //
    fn text_size(&self, zoom: f32, cx: &App) -> f32 {
        f32::from(cx.theme().mono_font_size) * zoom
    }

    /// Returns the editor line height at `zoom`.
    ///
    /// GPUI Kit rounds 1.5 × text size to whole pixels.
    fn line_height(zoom: f32, cx: &App) -> f32 {
        (EDITOR_LINE_HEIGHT * f32::from(cx.theme().mono_font_size) * zoom).round()
    }

    /// Returns the window x of the first text column in the last editor layout.
    ///
    /// The position is after the gutter and includes the horizontal scroll.
    fn text_left(&self, cx: &App) -> Option<Pixels> {
        let editor = self.editor.read(cx);
        let line = editor.visible_row_range()?.start;
        let start = gpui_kit::component::input::RopeExt::line_start_offset(editor.text(), line);
        editor.range_to_bounds(&(start..start)).map(|b| b.left())
    }

    /// Moves the column that was under the pointer back under it after a zoom layout.
    fn correct_zoom_anchor(&mut self, cx: &mut Context<Self>) {
        let Some((anchor, column)) = self.zoom_anchor_x else {
            return;
        };
        let laid_out = self.editor.read(cx).line_height();
        if self.zoom_scroll.is_some()
            || laid_out.is_none_or(|h| f32::from(h) != Self::line_height(self.zoom, cx))
        {
            return;
        }
        self.zoom_anchor_x = None;
        if let Some(x) = self.anchored_scroll_x(anchor, column, cx) {
            let offset = self.editor.read(cx).scroll_offset();
            if (x - offset.x).abs() > px(0.5) {
                self.editor.update(cx, |editor, cx| {
                    editor.set_scroll_offset(point(x, offset.y), cx);
                });
            }
        }
    }

    /// Returns the horizontal scroll that puts `column` at window x `anchor`.
    ///
    /// `column` is measured in text sizes from the first column, at the current zoom.
    /// The gutter does not scroll, so moving the first column by some distance moves
    /// the scroll by the same distance in the last editor layout.
    fn anchored_scroll_x(&self, anchor: Pixels, column: f32, cx: &App) -> Option<Pixels> {
        let left = self.text_left(cx)?;
        let want = anchor - px(column * self.text_size(self.zoom, cx));
        Some(self.editor.read(cx).scroll_offset().x + (want - left))
    }

    /// Scales the code by `factor`, or resets it to 100% for `None`.
    ///
    /// The code under the window point `anchor` stays still. Without an anchor, the
    /// top left of the editor stays still. Line height and gutter scale with the
    /// font, so the content scales by the zoom ratio.
    fn zoom_by(
        &mut self,
        factor: Option<f32>,
        anchor: Option<Point<Pixels>>,
        cx: &mut Context<Self>,
    ) {
        let zoom = factor.map_or(1., |factor| {
            (self.zoom * factor).clamp(*ZOOM.start(), *ZOOM.end())
        });

        if zoom != self.zoom {
            // Keep the column under the pointer for the later correction. Measure it
            // only from a layout at the current zoom.
            match anchor {
                Some(anchor)
                    if self.zoom_scroll.is_none()
                        && self
                            .zoom_anchor_x
                            .is_none_or(|(x, _)| (x - anchor.x).abs() > px(1.)) =>
                {
                    self.zoom_anchor_x = self.text_left(cx).map(|left| {
                        (
                            anchor.x,
                            f32::from(anchor.x - left) / self.text_size(self.zoom, cx),
                        )
                    });
                }
                Some(_) => {}
                None => self.zoom_anchor_x = None,
            }
            let ratio = zoom / self.zoom;

            // The GPUI Kit editor rounds its line height, round(1.5 × text size), to
            // whole pixels, so rows scale by their own ratio.
            let line = |zoom: f32| Self::line_height(zoom, cx);
            let laid_out = self.editor.read(cx).line_height();
            let ratio_y = if self.zoom_scroll.is_some()
                || laid_out.is_none_or(|height| f32::from(height) == line(self.zoom))
            {
                line(zoom) / line(self.zoom)
            } else {
                ratio
            };
            let pending = self.zoom_scroll;
            let target = self.editor.update(cx, |editor, cx| {
                let origin = editor.text_bounds().map_or(Point::default(), |b| b.origin);
                let anchor = anchor.map_or(point(0., 0.), |anchor| {
                    point(
                        f32::from(anchor.x - origin.x),
                        f32::from(anchor.y - origin.y),
                    )
                });
                let offset = pending.unwrap_or_else(|| editor.scroll_offset());
                let scaled = |anchor: f32, offset: Pixels, ratio: f32| {
                    px(anchor - (anchor - f32::from(offset)) * ratio)
                };
                let target = point(
                    scaled(anchor.x, offset.x, ratio),
                    scaled(anchor.y, offset.y, ratio_y),
                );
                editor.set_scroll_offset(target, cx);
                target
            });
            self.zoom = zoom;

            // Place the anchored column horizontally from the last layout. The growth
            // of the gutter is corrected after the next layout.
            let target = match self.zoom_anchor_x {
                Some((anchor, column)) => self
                    .anchored_scroll_x(anchor, column, cx)
                    .map_or(target, |x| point(x, target.y)),
                None => target,
            };
            self.editor
                .update(cx, |editor, cx| editor.set_scroll_offset(target, cx));
            self.zoom_scroll = Some(target);
            panel_hub::notify_session(cx);
            cx.notify();
        }
    }

    //
    // MARK: Refresh
    //
    fn refresh(&mut self, retry: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.edit_state.is_some() {
            return;
        }
        let hub = panel_hub::hub(cx);
        let hub = hub.read(cx);
        let previous_source = self.state.retained.as_ref().map(|context| context.source);
        self.state.refresh(
            &hub.sources,
            &hub.contexts,
            crate::workspace::workspaces::id(window),
        );
        let context = self.state.retained.clone();
        let knowledge = context.as_ref().and_then(|c| {
            hub.knowledge
                .get(&c.program.image)
                .and_then(|state| state.document.clone())
        });
        let annotation_revision = knowledge.as_ref().map(|knowledge| knowledge.revision());
        let key = context.as_ref().and_then(|c| {
            kirin_app::decompile::function_for_address(
                &c.program,
                c.address(),
                self.result
                    .as_ref()
                    .filter(|_| previous_source == Some(c.source)),
                hub.selection_owners.get(&c.source) == Some(&self.id),
            )
            .map(|entry| (c.program.image.clone(), c.program.revision, entry))
        });

        // Code outside every function is previewed from its start.
        let preview = context.as_ref().filter(|_| key.is_none()).and_then(|c| {
            kirin_app::decompile::preview(&c.program, knowledge.as_deref(), c.address())
        });
        let key = key.or_else(|| {
            let c = context.as_ref()?;
            let run = preview.as_ref()?;
            Some((c.program.image.clone(), c.program.revision, run.start))
        });

        // Without a function, the message depends on what the selection is, and it
        // changes as analysis decodes the bytes.
        let empty = key.is_none().then(|| {
            let unclassified = context
                .as_ref()
                .zip(knowledge.as_ref())
                .is_some_and(|(c, k)| {
                    let location = c.program.location(c.address());
                    let revision = c.program.revision;

                    if let Some((old_location, old_revision, old_knowledge, value)) =
                        &self.unclassified
                        && *old_location == location
                        && *old_revision == revision
                        && *old_knowledge == k.revision()
                    {
                        return *value;
                    }
                    let value =
                        kirin_app::decompile::manually_unclassified(&c.program, k, c.address());
                    self.unclassified = Some((location, revision, k.revision(), value));
                    value
                });
            empty_status(context.as_ref(), unclassified, cx)
        });

        if self.key == key
            && self.annotation_revision == annotation_revision
            && !retry
            && (empty.is_none() || self.status == empty)
            && self.preview.as_ref().map(|run| run.start) == preview.as_ref().map(|run| run.start)
        {
            return;
        }
        let inputs =
            context
                .as_ref()
                .zip(key.as_ref())
                .and_then(|(c, (_, _, entry))| match &preview {
                    Some(run) => Some(kirin_app::decompile::preview_inputs(&c.program, run)),
                    None => kirin_app::decompile::inputs(&c.program, *entry),
                });
        // When only the program revision changed, such as from background analysis
        // elsewhere in the program, keep the shown or pending result. Rebasing it to
        // the new revision keeps it current and its references followable.
        if !retry
            && self.annotation_revision == annotation_revision
            && inputs.is_some()
            && inputs == self.inputs
            && self.preview.is_some() == preview.is_some()
            && let (Some(old), Some(new)) = (&self.key, &key)
            && old.0 == new.0
            && old.2 == new.2
        {
            let revision = new.1;
            self.key = key;

            if self.valid {
                for result in self.result.iter_mut().chain(self.baseline.iter_mut()) {
                    kirin_app::decompile::rebase(result, revision);
                }
                cx.notify();
            }
            return;
        }
        self.inputs = inputs;
        self.preview = preview.clone();
        self.key = key.clone();
        self.annotation_revision = annotation_revision;
        self.generation += 1;
        self.warnings_open = false;
        self.valid = false;

        if let Some(request) = self.pending.take() {
            request.cancel();
        }
        let Some((_, _, function)) = key else {
            panel_hub::activity(self.id, None, cx);
            self.result = None;
            self.semantic_spans.clear();
            self.invalidate_decorations();
            self.baseline = None;
            self.editor
                .update(cx, |editor, cx| editor.set_value("", window, cx));
            self.remember_editor_text(cx);
            self.status = empty;
            return;
        };
        let context = context.expect("function requires context");
        let source = hub
            .views
            .get(&context.source)
            .and_then(|v| v.upgrade())
            .and_then(|v| v.read(cx).source().cloned());
        panel_hub::activity(self.id, None, cx);
        let Some(source) = source else {
            self.status = Some(Status::SourceUnavailable);
            return;
        };
        self.status = None;
        panel_hub::activity(
            self.id,
            Some(
                if self.result.is_some() {
                    "Refreshing decompiler (previous text shown)…"
                } else {
                    "Decompiling function…"
                }
                .into(),
            ),
            cx,
        );
        let request = DecompileRequest::default();
        self.pending = Some(request.clone());
        let generation = self.generation;
        let work = cx.background_executor().spawn(async move {
            let result = match preview {
                Some(run) => {
                    request.run_preview(&source, &context.program, run, knowledge.as_deref())
                }
                None => request.run_with_knowledge(
                    &source,
                    &context.program,
                    function,
                    knowledge.as_deref(),
                ),
            };
            result.map(|output| {
                let spans = semantic_style::spans(&output.display, Some(&context.program));
                (output, spans)
            })
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.generation != generation {
                    return;
                }
                this.pending = None;
                panel_hub::activity(this.id, None, cx);

                match result {
                    Ok((mut result, spans)) => {
                        // The program revision may have advanced while this ran with the
                        // same inputs. The key holds the latest revision.
                        if let Some((_, revision, _)) = &this.key {
                            kirin_app::decompile::rebase(&mut result.baseline, *revision);
                            kirin_app::decompile::rebase(&mut result.display, *revision);
                        }
                        this.baseline = Some(result.baseline);
                        let result = result.display;
                        this.fields =
                            kirin_app::decompile::fields::local_fields(&result).unwrap_or_default();
                        let retained_viewport = this
                            .result
                            .as_ref()
                            .filter(|previous| previous.function == result.function)
                            .map(|previous| {
                                let editor = this.editor.read(cx);
                                let cursor = editor.cursor();
                                let position = previous
                                    .addresses_for_selection(cursor..cursor)
                                    .into_iter()
                                    .find_map(|address| {
                                        result.mapped_ranges(address).first().map(|r| r.start)
                                    })
                                    .unwrap_or_else(|| {
                                        let mut position = cursor.min(result.code.len());

                                        while !result.code.is_char_boundary(position) {
                                            position -= 1;
                                        }
                                        position
                                    });
                                (editor.scroll_offset(), position)
                            });
                        let position = retained_viewport.map_or(0, |(_, position)| position);
                        this.last_text_selection = position..position;
                        this.editor.update(cx, |editor, cx| {
                            editor.set_highlighter(result.language.clone(), cx);
                            editor.set_value(result.code.clone(), window, cx);
                            editor.set_selected_range(position..position, cx);

                            if let Some((offset, _)) = retained_viewport {
                                editor.set_scroll_offset(offset, cx);
                            }
                        });
                        this.remember_editor_text(cx);
                        this.semantic_spans = spans;
                        this.invalidate_decorations();

                        // A preview has no function, so its prototype is not published.
                        if this.preview.is_none() {
                            publish_signature(&result, cx);
                        }
                        this.type_scope.borrow_mut().show(
                            this.state
                                .retained
                                .as_ref()
                                .map(|context| context.program.clone()),
                            &result,
                        );
                        this.result = Some(result);
                        this.valid = true;

                        if retained_viewport.is_none() {
                            this.synced_selection = None;
                        }
                    }
                    Err(error) => {
                        this.status = Some(Status::Failed(error.to_string()));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn function_name(&self) -> Option<String> {
        let context = self.state.retained.as_ref()?;
        let (_, _, address) = self.key.as_ref()?;
        let function = context.program.function_at(*address)?;
        Some(function.name.clone())
    }

    /// Returns `true` if the text may be edited.
    ///
    /// Only the current result for a function is editable, not a preview.
    fn editable(&self) -> bool {
        self.is_current() && self.preview.is_none()
    }

    fn is_current(&self) -> bool {
        self.valid
            && self.baseline.as_ref().is_some_and(|baseline| {
                self.result.as_ref().is_some_and(|r| {
                    r.function == baseline.function && r.revision == baseline.revision
                })
            })
            && self.result.as_ref().is_some_and(|r| {
                self.key.as_ref()
                    == Some(&(
                        r.function.image.clone(),
                        r.revision,
                        r.function.virtual_address,
                    ))
            })
            && self.pending.is_none()
    }
}

//
// MARK: Panel traits
//
impl Focusable for DecompilerPanel {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.editor.focus_handle(cx)
    }
}
impl EventEmitter<PanelEvent> for DecompilerPanel {}
impl BasePanel for DecompilerPanel {
    fn on_added_to(
        &mut self,
        _: WeakEntity<gpui_kit::component::dock::TabGroup>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The panel may have moved to another window, so watch the editor there.
        self.editor_watch = Self::watch_editor(&self.editor, window, cx);
    }

    fn closable(&self, _: &App) -> bool {
        self.edit_state.is_none()
    }

    fn panel_name(&self) -> &'static str {
        "kirin.decompiler"
    }

    fn dump(&self, _: &App) -> PanelState {
        let mut state = PanelState::new("kirin.decompiler");
        state.info = PanelInfo::panel(serde_json::json!({
            "version": 1,
            "id": self.id,
            "binding": self.state.binding,
            "zoom": self.zoom,
        }));
        state
    }
}
impl Panel for DecompilerPanel {
    fn title_suffix(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        crate::workspace::tabs::take_search(cx.entity_id(), cx)
    }

    fn dropdown_menu(
        &mut self,
        menu: gpui_kit::component::menu::PopupMenu,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::component::menu::PopupMenu {
        if self.edit_state.is_some() {
            return menu.item(PopupMenuItem::new("Save or cancel the edit first").disabled(true));
        }
        let menu =
            crate::panels::source_menu::source_menu(menu, &self.state, cx, |this, mode, cx| {
                mode.apply(&mut this.state);
                panel_hub::notify_session(cx);
                cx.notify();
            });
        crate::workspace::detached::menu_item(menu.separator(), cx.entity_id(), window)
    }

    fn title(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::workspace::dock_skin::tab_title(
            cx.entity_id(),
            crate::workspace::dock_skin::panel_title(
                "Decompiler",
                self.result
                    .as_ref()
                    .map(|r| format!(": {}", r.name))
                    .unwrap_or_default(),
                cx,
            )
            .child(crate::panels::source_menu::binding_toggle(
                &self.state,
                self.edit_state.is_none(),
                cx,
                |this, mode, cx| {
                    mode.apply(&mut this.state);
                    panel_hub::notify_session(cx);
                    cx.notify();
                },
            )),
            None,
            false,
            cx,
        )
    }
}

//
// MARK: Render
//
impl Render for DecompilerPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.correct_zoom_anchor(cx);

        // The editor lays out and applies any zoom scroll in this frame, and the
        // anchor correction needs one more render after that.
        self.zoom_scroll = None;

        if self.zoom_anchor_x.is_some() {
            window.request_animation_frame();
        }

        // Type names are offered only in a declaration draft, or in a declaration
        // where a keystroke is about to start a draft.
        self.type_scope.borrow_mut().draft(
            self.edit_state
                .as_ref()
                .filter(|edit| edit.declaration().is_some())
                .map(|edit| edit.draft.fixed_lengths()),
            self.result.is_some() && self.edit_state.is_none(),
        );
        self.refresh(false, window, cx);
        let current = self.is_current();
        let ranges = if current && self.edit_state.is_none() {
            self.result
                .as_ref()
                .zip(self.state.retained.as_ref())
                .map(|(r, c)| r.ranges_for_selection(&c.selection))
                .unwrap_or_default()
        } else {
            vec![]
        };

        if current
            && self.edit_state.is_none()
            && !self.state.source_closed
            && !matches!(self.state.binding, Binding::Pinned { .. })
            && let Some(context) = &self.state.retained
        {
            let owner = panel_hub::hub(cx)
                .read(cx)
                .selection_owners
                .get(&context.source)
                .copied();
            let target = (context.source, context.selection.clone(), owner);

            if self.synced_selection.as_ref() != Some(&target) {
                self.synced_selection = Some(target);
                let cursor = self.editor.read(cx).cursor();
                let position = if ranges.iter().any(|r| r.contains(&cursor)) {
                    cursor
                } else {
                    ranges.first().map_or(cursor, |r| r.start)
                };

                // Incoming program selections replace any independent editor selection.
                self.last_text_selection = position..position;
                self.editor.update(cx, |editor, cx| {
                    editor.set_selected_range(position..position, cx)
                });
            }
        }
        let editor_owns_selection = self.state.retained.as_ref().is_some_and(|context| {
            panel_hub::hub(cx)
                .read(cx)
                .selection_owners
                .get(&context.source)
                == Some(&self.id)
        });
        let ranges = if editor_owns_selection {
            let editor = self.editor.read(cx);
            let selected = editor.selected_range();

            // GPUI Kit hides the native selection when focus leaves the editor or window.
            // Keep it visible as a decoration then, but never paint both highlights.
            if !selected.is_empty()
                && (!window.is_window_active() || !editor.has_selection_focus(window, cx))
            {
                vec![selected]
            } else {
                vec![]
            }
        } else {
            ranges
        };

        let style = HighlightStyle {
            background_color: Some(cx.theme().selection),
            ..Default::default()
        };

        if let Some(decorations) =
            self.semantic_cache
                .update(&self.semantic_spans, self.edit_state.as_ref(), cx)
        {
            self.semantic_decorations.set(decorations, cx);
        }
        let mut decorations = Vec::new();
        decorations.extend(ranges.into_iter().map(|r| TextDecoration::new(r, style)));

        if let Some(edit) = &self.edit_state {
            for range in &edit.occurrences {
                if let Some(range) = edit.draft.unchanged_range(range.clone()) {
                    decorations.push(TextDecoration::new(
                        range,
                        HighlightStyle {
                            background_color: Some(cx.theme().primary.opacity(0.12)),
                            underline: Some(UnderlineStyle {
                                thickness: px(1.),
                                color: Some(cx.theme().primary.opacity(0.5)),
                                wavy: false,
                            }),
                            ..Default::default()
                        },
                    ));
                }
            }
            decorations.push(TextDecoration::new(
                edit.draft.range(),
                HighlightStyle {
                    underline: Some(UnderlineStyle {
                        thickness: px(1.),
                        color: Some(cx.theme().primary),
                        wavy: false,
                    }),
                    ..Default::default()
                },
            ));
        }
        self.hover_reference(window.mouse_position(), window.modifiers(), cx);

        if let Some(reference) = &self.reference_navigation.hovered {
            decorations.push(TextDecoration::new(
                reference.range.clone(),
                HighlightStyle {
                    color: Some(cx.theme().primary),
                    underline: Some(UnderlineStyle {
                        thickness: px(1.),
                        color: Some(cx.theme().primary),
                        wavy: false,
                    }),
                    ..Default::default()
                },
            ));
        }
        if self.last_decorations.as_ref() != Some(&decorations) {
            self.decorations.set(decorations.clone(), cx);
            self.last_decorations = Some(decorations);
        }
        let source_available = self.state.retained.as_ref().is_some_and(|context| {
            panel_hub::hub(cx)
                .read(cx)
                .views
                .get(&context.source)
                .and_then(|view| view.upgrade())
                .is_some_and(|view| view.read(cx).source().is_some())
        });
        let language_menu = self.language_menu(current, cx);
        let suggestions = self.suggestions_menu(cx);
        let warning_count = self
            .result
            .as_ref()
            .map_or(0, |result| result.warnings.len());
        let mut body = div()
            .key_context("Decompiler")
            .on_action(cx.listener(|this, _: &ZoomIn, _, cx| this.zoom_by(Some(1.1), None, cx)))
            .on_action(
                cx.listener(|this, _: &ZoomOut, _, cx| this.zoom_by(Some(1. / 1.1), None, cx)),
            )
            .on_action(cx.listener(|this, _: &ResetZoom, _, cx| this.zoom_by(None, None, cx)))
            .capture_action(cx.listener(
                |this, action: &identifier_menu::RenameIdentifier, window, cx| {
                    this.rename_identifier(action, window, cx);
                    cx.stop_propagation();
                },
            ))
            .capture_action(cx.listener(
                |this, action: &identifier_menu::RetypeIdentifier, window, cx| {
                    this.retype_identifier(action, window, cx);
                    cx.stop_propagation();
                },
            ))
            .capture_action(cx.listener(
                |this, action: &identifier_menu::OverrideCallSignature, window, cx| {
                    this.override_call_signature(action, window, cx);
                    cx.stop_propagation();
                },
            ))
            .capture_action(cx.listener(
                |this, action: &identifier_menu::DisplayConstant, window, cx| {
                    this.display_constant(action, window, cx);
                    cx.stop_propagation();
                },
            ))
            .capture_action(cx.listener(
                |this, action: &identifier_menu::ForceUnionField, window, cx| {
                    this.force_union_field(action, window, cx);
                    cx.stop_propagation();
                },
            ))
            .capture_action(cx.listener(
                |this, action: &identifier_menu::SplitVariable, window, cx| {
                    this.split_variable(action, window, cx);
                    cx.stop_propagation();
                },
            ))
            .capture_action(cx.listener(
                |this, action: &structure_from_uses::CreateStructure, window, cx| {
                    this.create_structure(action, window, cx);
                    cx.stop_propagation();
                },
            ))
            .capture_action(cx.listener(
                |this, action: &structure_from_uses::AutoFill, window, cx| {
                    this.auto_fill(action, window, cx);
                    cx.stop_propagation();
                },
            ))
            .capture_action(cx.listener(
                |this, action: &identifier_menu::EditSignature, window, cx| {
                    this.edit_signature(action, window, cx);
                    cx.stop_propagation();
                },
            ))
            .capture_action(cx.listener(
                |this, action: &identifier_menu::FollowToken, window, cx| {
                    this.follow_token(action, window, cx);
                    cx.stop_propagation();
                },
            ))
            .capture_action(cx.listener(
                |this, _: &gpui_kit::component::input::Undo, window, cx| {
                    if this.editor.focus_handle(cx).is_focused(window) {
                        this.edit_history(false, window, cx);
                        cx.stop_propagation();
                    } else {
                        cx.propagate();
                    }
                },
            ))
            .capture_action(cx.listener(
                |this, _: &gpui_kit::component::input::Redo, window, cx| {
                    if this.editor.focus_handle(cx).is_focused(window) {
                        this.edit_history(true, window, cx);
                        cx.stop_propagation();
                    } else {
                        cx.propagate();
                    }
                },
            ))
            .capture_action(cx.listener(
                |this, _: &gpui_kit::component::input::Backspace, window, cx| {
                    if this.guard_draft_deletion(true, window, cx) {
                        cx.stop_propagation();
                    } else {
                        cx.propagate();
                    }
                },
            ))
            .capture_action(cx.listener(
                |this, _: &gpui_kit::component::input::Delete, window, cx| {
                    if this.guard_draft_deletion(false, window, cx) {
                        cx.stop_propagation();
                    } else {
                        cx.propagate();
                    }
                },
            ))
            .capture_action(cx.listener(
                |this, action: &gpui_kit::component::input::Enter, window, cx| {
                    if this.editor.focus_handle(cx).is_focused(window)
                        && !this.editor.read(cx).completion_menu_state().open
                        && this
                            .edit_state
                            .as_ref()
                            .is_some_and(|edit| !edit.is_comment() || !action.shift)
                    {
                        this.commit_edit(window, cx);
                        cx.stop_propagation();
                    } else {
                        cx.propagate();
                    }
                },
            ))
            .capture_action(cx.listener(
                |this, _: &gpui_kit::component::input::Escape, window, cx| {
                    if this.edit_state.is_some()
                        && !this.editor.read(cx).search_session().open
                        && !this.editor.read(cx).completion_menu_state().open
                        && this.editor.focus_handle(cx).is_focused(window)
                    {
                        this.cancel_edit(window, cx);
                        cx.stop_propagation();
                    } else {
                        cx.propagate();
                    }
                },
            ))
            .size_full()
            .min_h_0()
            .flex()
            .flex_col()
            .text_sm()
            .child(
                Toolbar::new("decompiler-toolbar")
                    .small()
                    .flex_wrap()
                    .px_2()
                    .flex_shrink_0()
                    .w_full()
                    .child(
                        Button::new("pseudo-retry")
                            .small()
                            .ghost()
                            .icon(IconName::RotateCw)
                            .accessibility_label("Refresh decompilation")
                            .disabled(
                                self.pending.is_some() || self.key.is_none() || !source_available,
                            )
                            .tooltip(if source_available {
                                "Decompile this function again"
                            } else {
                                "Open the source binary to decompile"
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.refresh(true, window, cx);
                                cx.notify();
                            })),
                    )
                    .content(language_menu)
                    .when_some(suggestions, |toolbar, menu| toolbar.content(menu))
                    .child(
                        Button::new("decompiler-comment")
                            .small()
                            .ghost()
                            .icon(gpui_kit::assets::IconName::MessageSquare)
                            .accessibility_label("Edit statement comment")
                            .tooltip("Add or edit statement comment")
                            .disabled(
                                !current
                                    || self.preview.is_some()
                                    || !source_available
                                    || self.edit_state.is_some()
                                    || matches!(self.state.binding, Binding::Pinned { .. })
                                    || self
                                        .result
                                        .as_ref()
                                        .and_then(|result| {
                                            kirin_app::decompile::fields::comment_field(
                                                result,
                                                self.editor.read(cx).cursor(),
                                            )
                                        })
                                        .is_none(),
                            )
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.begin_comment(window, cx);
                            })),
                    )
                    .when(warning_count > 0, |toolbar| {
                        let view = cx.entity().downgrade();
                        toolbar.content(
                            Popover::new("decompiler-warnings-popover")
                                .open(self.warnings_open)
                                .on_open_change(cx.listener(|this, open, _, cx| {
                                    this.warnings_open = *open;
                                    cx.notify();
                                }))
                                .trigger(
                                    Button::new("decompiler-warnings")
                                        .small()
                                        .ghost()
                                        .icon(
                                            gpui_kit::component::Icon::new(IconName::TriangleAlert)
                                                .text_color(cx.theme().warning),
                                        )
                                        .accessibility_label(format!(
                                            "Show {warning_count} decompiler warnings"
                                        ))
                                        .tooltip(format!("{warning_count} decompiler warnings")),
                                )
                                .content(move |_, window, cx| {
                                    let warnings = view
                                        .upgrade()
                                        .and_then(|view| {
                                            view.read(cx)
                                                .result
                                                .as_ref()
                                                .map(|result| result.warnings.clone())
                                        })
                                        .unwrap_or_default();
                                    div()
                                        .w(px((f32::from(window.viewport_size().width) - 32.)
                                            .clamp(240., 480.)))
                                        .flex()
                                        .flex_col()
                                        .gap_2()
                                        .child(
                                            div().text_sm().font_weight(FontWeight::MEDIUM).child(
                                                format!("Decompiler warnings ({})", warnings.len()),
                                            ),
                                        )
                                        .child(
                                            div()
                                                .id("decompiler-warning-list")
                                                .max_h(px((f32::from(
                                                    window.viewport_size().height,
                                                ) - 180.)
                                                    .clamp(96., 320.)))
                                                .overflow_y_scroll()
                                                .text_xs()
                                                .children(
                                                    warnings
                                                        .into_iter()
                                                        .map(|warning| div().py_1().child(warning)),
                                                ),
                                        )
                                }),
                        )
                    })
                    .child(
                        Button::new("copy-decompiled-text")
                            .small()
                            .ghost()
                            .icon(IconName::Copy)
                            .accessibility_label("Copy function")
                            .tooltip("Copy decompiled function")
                            .disabled(!current)
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.is_current()
                                    && let Some(result) = &this.result
                                {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        this.edit_state.as_ref().map_or_else(
                                            || result.code.clone(),
                                            |edit| edit.draft.document(),
                                        ),
                                    ));
                                }
                            })),
                    )
                    .content(div().flex_1())
                    .child(
                        Button::new("find-decompiled-text")
                            .small()
                            .ghost()
                            .icon(IconName::Search)
                            .selected(self.editor.read(cx).search_session().open)
                            .accessibility_label("Find in decompiled text")
                            .tooltip(if self.editor.read(cx).search_session().open {
                                "Close search (Esc)".to_owned()
                            } else {
                                format!("Find ({COMMAND_KEY}F)")
                            })
                            .disabled(self.result.is_none())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.editor.update(cx, |editor, cx| {
                                    if editor.search_session().open {
                                        editor.close_search(cx);
                                        editor.focus_handle(cx).focus(window, cx);
                                    } else {
                                        editor.open_search(false, cx);
                                    }
                                });
                            })),
                    ),
            );
        if self.state.source_closed {
            body = body.child(panel_state::notice(
                if matches!(self.state.binding, Binding::Pinned { .. }) {
                    "Source closed. Activate a program and choose Follow program view to reconnect."
                } else {
                    "Source closed. Activate a program to reconnect."
                },
                Tone::Neutral,
                false,
                cx,
            ));
        }
        if self.preview.is_some() && self.result.is_some() {
            body = body.child(panel_state::notice(
                format!(
                    "Preview: this code isn't assigned a function. Create a function at its start{} to edit it.",
                    crate::keybindings::first_text("kirin.create-function", cx)
                        .map_or_else(String::new, |key| format!(" ({key})"))
                ),
                Tone::Neutral,
                false,
                cx,
            ));
        }
        if self.edit_state.is_none() {
            let refreshing = self.pending.is_some();

            match (&self.status, self.result.is_some()) {
                // Retained text stays readable while it refreshes or after a failure.
                (_, true) if refreshing => {
                    body = body.child(panel_state::notice("Refreshing…", Tone::Neutral, true, cx));
                }
                (Some(status), true) => {
                    body = body.child(panel_state::notice(
                        format!("{}. Showing the previous text.", status.title()),
                        status.tone(),
                        false,
                        cx,
                    ));
                }
                (_, false) if refreshing => {
                    body = body.child(panel_state::loading(
                        "Decompiling…",
                        self.function_name().map(Into::into),
                    ));
                }
                (Some(status), false) => {
                    body = body.child(panel_state::empty(
                        status.icon(),
                        status.tone(),
                        status.title(),
                        status.detail().map(Into::into),
                        cx,
                    ));
                }
                (None, _) => {}
            }
        }
        let menu_view = cx.entity().downgrade();
        body.when(self.result.is_some(), |body| {
            body.child(
                div()
                    .flex_1()
                    .min_h_0()
                    .font_family(cx.theme().mono_font_family.clone())
                    .id("decompiler-editor-surface")
                    .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                        if !*hovered && this.reference_navigation.hovered.take().is_some() {
                            cx.notify();
                        }
                    }))
                    .relative()
                    .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                        this.hover_reference(event.position, event.modifiers, cx);
                    }))
                    .on_modifiers_changed(cx.listener(
                        |this, event: &ModifiersChangedEvent, window, cx| {
                            this.hover_reference(window.mouse_position(), event.modifiers, cx);
                        },
                    ))
                    .capture_any_mouse_down(cx.listener(
                        |this, event: &MouseDownEvent, window, cx| {
                            this.menu_position =
                                (event.button == MouseButton::Right).then_some(event.position);
                            this.follow_reference(event, window, cx);
                        },
                    ))
                    .child({
                        // Forms open below the last right-click or the caret line, or near the
                        // top of the code when the caret is scrolled away.
                        let editor = self.editor.clone();
                        let menu_position = self.menu_position;
                        canvas(
                            move |bounds, window, cx| {
                                if !editor.focus_handle(cx).contains_focused(window, cx) {
                                    return;
                                }
                                // `cursor_layout` is the only caret geometry that the editor
                                // exposes, although GPUI Kit leaves it out of its docs.
                                let caret = editor.read(cx).cursor_layout();
                                let anchor = match (menu_position, caret) {
                                    (Some(position), Some((_, line_height))) => {
                                        form_popover::Anchor::Item(Bounds::new(
                                            point(position.x, position.y - line_height / 2.),
                                            size(px(1.), line_height),
                                        ))
                                    }
                                    (None, Some((caret, line_height)))
                                        if bounds.contains(&caret.origin) =>
                                    {
                                        form_popover::Anchor::Item(Bounds::new(
                                            caret.origin,
                                            size(caret.size.width, line_height),
                                        ))
                                    }
                                    _ => form_popover::Anchor::Area(bounds),
                                };
                                form_popover::anchor(anchor, window, cx);
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                    })
                    .child({
                        // Ctrl+wheel zooms. The handler runs in the capture phase, before
                        // the editor scrolls.
                        let zoom_view = cx.entity().downgrade();
                        canvas(
                            |_, _, _| {},
                            move |bounds, _, window, _| {
                                let pinch_view = zoom_view.clone();
                                window.on_mouse_event(move |event: &ScrollEvent, phase, _, cx| {
                                    if phase != DispatchPhase::Capture
                                        || !crate::keybindings::command_held(&event.modifiers)
                                        || !bounds.contains(&event.position)
                                    {
                                        return;
                                    }
                                    let delta = event.delta.pixel_delta(px(24.));
                                    let factor = (f32::from(delta.y) * 0.002).exp();
                                    let _ = zoom_view.update(cx, |this, cx| {
                                        this.zoom_by(Some(factor), Some(event.position), cx)
                                    });
                                    cx.stop_propagation();
                                });

                                // A touchpad pinch zooms the same way.
                                window.on_mouse_event(move |event: &PinchEvent, phase, _, cx| {
                                    if phase != DispatchPhase::Capture
                                        || !bounds.contains(&event.position)
                                    {
                                        return;
                                    }
                                    let _ = pinch_view.update(cx, |this, cx| {
                                        if let Some(factor) = this.pinch.factor(event) {
                                            this.zoom_by(Some(factor), Some(event.position), cx)
                                        }
                                    });
                                    cx.stop_propagation();
                                });
                            },
                        )
                        .absolute()
                        .size_full()
                    })
                    .child(
                        Editor::new(&self.editor)
                            .text_size(cx.theme().mono_font_size * self.zoom)
                            .context_menu(move |menu, _, cx| {
                                if let Some(view) = menu_view.upgrade() {
                                    view.read(cx).identifier_menu(menu, cx)
                                } else {
                                    menu
                                }
                            })
                            .readonly(
                                self.saving
                                    || (!(current && self.preview.is_none())
                                        && self.edit_state.is_none()),
                            )
                            .appearance(false)
                            .bordered(false)
                            .h_full(),
                    )
                    .when_some(
                        self.reference_navigation.hovered.as_ref(),
                        |body, reference| {
                            body.child(reference_navigation::pointer(
                                self.editor.clone(),
                                reference.range.clone(),
                            ))
                        },
                    ),
            )
        })
        .when(self.edit_state.is_some(), |body| {
            let is_comment = self
                .edit_state
                .as_ref()
                .is_some_and(|edit| edit.is_comment());
            let title = self.edit_state.as_ref().map_or_else(String::new, |edit| {
                if edit.is_comment() {
                    "Editing comment".into()
                } else if let Some(prototype) = edit.declaration() {
                    if prototype {
                        "Editing the prototype".into()
                    } else {
                        format!("Editing {}", edit.draft.original_value())
                    }
                } else if let Some(owner) = edit.member_owner() {
                    format!("Renaming field {owner}.{}", edit.draft.original_value())
                } else {
                    format!("Renaming {}", edit.draft.original_value())
                }
            });
            let changed = self
                .edit_state
                .as_ref()
                .is_some_and(|edit| edit.draft.changed());
            body.child(
                div()
                    .flex()
                    .flex_col()
                    .flex_shrink_0()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().secondary.opacity(0.35))
                    .px_3()
                    .py_2()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .text_xs()
                                    .child(
                                        div()
                                            .id("decompiler-draft-target")
                                            .min_w_0()
                                            .truncate()
                                            .font_weight(FontWeight::MEDIUM)
                                            .child(title.clone())
                                            .tooltip(move |window, cx| {
                                                gpui_kit::component::tooltip::Tooltip::new(
                                                    title.clone(),
                                                )
                                                .build(window, cx)
                                            }),
                                    )
                                    .child(div().text_color(cx.theme().muted_foreground).child(
                                        if self.saving {
                                            "Saving…"
                                        } else if self.edit_error.is_some() {
                                            "Not saved"
                                        } else if changed {
                                            "Unsaved changes"
                                        } else {
                                            "No changes"
                                        },
                                    )),
                            )
                            .child(
                                Button::new("cancel-local-name")
                                    .small()
                                    .ghost()
                                    .label("Cancel")
                                    .tooltip("Cancel (Esc)")
                                    .disabled(self.saving)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.cancel_edit(window, cx)
                                    })),
                            )
                            .child(
                                Button::new("save-local-name")
                                    .small()
                                    .primary()
                                    .label("Save")
                                    .tooltip(if is_comment {
                                        "Save (Enter). New line (Shift+Enter)"
                                    } else {
                                        "Save (Enter)"
                                    })
                                    .loading(self.saving)
                                    .disabled(self.saving)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.commit_edit(window, cx)
                                    })),
                            ),
                    )
                    .when_some(self.edit_error.clone(), |footer, error| {
                        footer.child(
                            div()
                                .flex()
                                .items_start()
                                .gap_2()
                                .text_xs()
                                .line_height(px(16.))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .size(px(16.))
                                        .flex_shrink_0()
                                        .child(
                                            Icon::new(IconName::TriangleAlert)
                                                .size_3()
                                                .text_color(cx.theme().warning),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("decompiler-draft-error")
                                        .flex_1()
                                        .min_w_0()
                                        .max_h(px(72.))
                                        .overflow_y_scroll()
                                        .child(error),
                                ),
                        )
                    }),
            )
        })
    }
}

//
// MARK: Status
//
/// Returns the status explaining why there is nothing to decompile at the selection.
fn empty_status(
    context: Option<&kirin_app::context::ProgramContext>,
    unclassified: bool,
    cx: &App,
) -> Status {
    // Bytes the user marked unclassified are not code, even inside a function, so
    // the status says so instead of "no function". Disassembled code outside every
    // function gets its own status, because only functions are decompiled.
    let code = context.is_some_and(|c| {
        let program = &c.program;
        let address = c.address();
        let next = program
            .instructions
            .partition_point(|i| i.address <= address);
        program.instructions[..next]
            .last()
            .is_some_and(|i| address < i.address.saturating_add(i.bytes.len() as u64))
    });

    if unclassified {
        Status::Unclassified(crate::keybindings::first_text("kirin.disassemble", cx))
    } else if code {
        Status::OutsideFunction(crate::keybindings::first_text("kirin.create-function", cx))
    } else {
        Status::NoFunction
    }
}

/// Reason that the decompiler has no current text.
#[derive(Clone, PartialEq)]
enum Status {
    NoFunction,

    /// Selection is in bytes the user marked unclassified.
    ///
    /// Holds the disassemble shortcut, if bound.
    Unclassified(Option<String>),

    /// Selection is code that belongs to no function.
    ///
    /// Holds the create function shortcut, if bound.
    OutsideFunction(Option<String>),
    SourceUnavailable,
    Failed(String),
}
impl Status {
    fn title(&self) -> &'static str {
        match self {
            Self::NoFunction => "No function selected",
            Self::Unclassified(_) => "Marked unclassified",
            Self::OutsideFunction(_) => "Not in a function",
            Self::SourceUnavailable => "Source binary unavailable",
            Self::Failed(_) => "Decompilation failed",
        }
    }

    fn detail(&self) -> Option<String> {
        match self {
            Self::NoFunction => Some("Select an address inside a function to decompile it.".into()),
            Self::Unclassified(shortcut) => Some(format!(
                "These bytes are marked unclassified, so they are not decompiled. Disassemble them{} to treat them as code again.",
                shortcut
                    .as_ref()
                    .map_or_else(String::new, |key| format!(" ({key})"))
            )),
            Self::OutsideFunction(shortcut) => Some(format!(
                "This code belongs to no function. Create a function where it starts{} to decompile it.",
                shortcut
                    .as_ref()
                    .map_or_else(String::new, |key| format!(" ({key})"))
            )),
            Self::SourceUnavailable => {
                Some("Import the binary again to decompile this function.".into())
            }
            Self::Failed(error) => Some(error.clone()),
        }
    }

    fn icon(&self) -> IconName {
        match self {
            Self::NoFunction | Self::Unclassified(_) | Self::OutsideFunction(_) => {
                IconName::FileText
            }
            Self::SourceUnavailable => IconName::File,
            Self::Failed(_) => IconName::TriangleAlert,
        }
    }

    fn tone(&self) -> Tone {
        match self {
            Self::NoFunction | Self::Unclassified(_) | Self::OutsideFunction(_) => Tone::Neutral,
            Self::SourceUnavailable | Self::Failed(_) => Tone::Warning,
        }
    }
}
