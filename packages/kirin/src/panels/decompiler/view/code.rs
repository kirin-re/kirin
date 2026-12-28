//! Code editor backed by the decompiler model's document.
//!
//! Attaches the panel's key handling, pointer actions, marks, and context menu to the editor.

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

use crate::state::App;
use zgui::prelude::*;
use zgui::reactive::{RenderEffect, UnsyncCallback};
use zgui::vocab::{Key, KeyEvent, NamedKey};
use zgui_editor::{
    Command, Decoration, EditOptions, EditorConfig, EditorEvent, EditorHandle, EditorProps,
    KeyFilter, Selection, UnderlineStyle,
};
use zgui_ui::prelude::*;

use crate::panels::decompiler::languages;
use crate::panels::decompiler::menu;
use crate::panels::decompiler::model::{CODE_SIZE, Decompiler};
use crate::panels::decompiler::refresh::floor_char_boundary;
use crate::panels::decompiler::search;
use crate::panels::decompiler::semantic_style;
use crate::panels::decompiler::type_completion::Completion;
use crate::panels::decompiler::view::completion::CompletionPopupProps;
use crate::panels::decompiler::view::theme_colors::ThemeColorsProps;

//
// MARK: Editor events
//

/// Sets `range` as the editor's sole selection.
///
/// If `reversed` is true, the head is at the start of `range`.
pub(crate) fn place_selection(
    handle: &EditorHandle,
    writing: &Rc<Cell<bool>>,
    range: Range<usize>,
    reversed: bool,
) {
    let (anchor, head) = if reversed {
        (range.end, range.start)
    } else {
        (range.start, range.end)
    };
    let before = writing.replace(true);
    handle.command(Command::SetSelections {
        selections: vec![Selection::new(anchor, head)],
        primary: 0,
    });
    writing.set(before);
}

/// Returns the primary selection as a range and whether its head is before its anchor.
fn primary(handle: &EditorHandle) -> (Range<usize>, bool) {
    handle.query(|snapshot| {
        let selection = snapshot.selections().primary();
        (selection.range(), selection.head < selection.anchor)
    })
}

/// Returns `true` if the platform command key is the only modifier held.
///
/// The command key is Cmd on macOS and Ctrl elsewhere.
pub(crate) fn command_only(modifiers: Modifiers) -> bool {
    let command = if cfg!(target_os = "macos") {
        modifiers.meta()
    } else {
        modifiers.control()
    };
    command && !modifiers.alt() && !modifiers.shift()
}

/// Returns `true` if the platform command key is held, regardless of other modifiers.
fn command_held(modifiers: Modifiers) -> bool {
    if cfg!(target_os = "macos") {
        modifiers.meta()
    } else {
        modifiers.control()
    }
}

impl Decompiler {
    /// Applies an editor-reported edit to the open draft, or starts a new draft for it.
    ///
    /// Restores the previous editor text if the edit falls outside the draft field or is refused.
    fn edited(self) {
        let Some(handle) = self.editor.get_untracked() else {
            return;
        };
        self.hovered.set(None);
        let text = self.text();
        let (selection, reversed) = primary(&handle);
        let within = self.edit.with_untracked(|edit| {
            edit.as_ref().is_none_or(|edit| {
                edit.draft
                    .contains_proposed_selection(&text, selection.clone())
            })
        });
        if !within || !self.accept_edit(&text) {
            let previous = self
                .edit
                .with_untracked(|edit| edit.as_ref().map(|edit| edit.draft.document()))
                .or_else(|| {
                    self.result
                        .with_untracked(|r| r.as_ref().map(|r| r.code.clone()))
                })
                .unwrap_or_default();
            let mut position = self
                .selection
                .with_untracked(|(range, _)| range.start)
                .min(previous.len());
            if let Some(field) = self
                .edit
                .with_untracked(|e| e.as_ref().map(|e| e.draft.range()))
            {
                position = position.clamp(field.start, field.end);
            }
            let position = floor_char_boundary(&previous, position);
            self.completion_closed();
            self.show_text(&previous, position..position, false);
            return;
        }
        self.remember_text();
        self.selection.set((selection, reversed));
        self.text_version.update(|version| *version += 1);
    }

    /// Handles a selection move in the editor without an edit.
    fn selection_moved(self) {
        let Some(handle) = self.editor.get_untracked() else {
            return;
        };
        let rope = self.document.with_value(zgui_editor::Document::rope);
        if !self.inner.with_value(|inner| inner.accepted.matches(&rope)) {
            return;
        }
        let (selection, reversed) = primary(&handle);
        let changed = self.selection.with_untracked(|(old, _)| *old != selection);
        self.selection.set((selection.clone(), reversed));
        if !changed {
            return;
        }
        self.completion_closed();
        let outside = self.edit.with_untracked(|edit| {
            edit.as_ref().is_some_and(|edit| {
                let field = edit.draft.range();
                selection.start < field.start || selection.end > field.end
            })
        });
        if outside && self.focused.get_untracked() {
            self.commit_edit();
        }
        self.sync_to_program(selection);
    }

    /// Offers type names after typing in a declaration.
    fn complete_types(self, inserted: &str) {
        if !crate::panels::decompiler::type_completion::triggers(inserted) {
            self.completion_closed();
            return;
        }
        let (fixed, may_start) = self.edit.with_untracked(|edit| {
            (
                edit.as_ref()
                    .filter(|edit| edit.declaration().is_some())
                    .map(|edit| edit.draft.fixed_lengths()),
                self.result.with_untracked(Option::is_some) && edit.is_none(),
            )
        });
        let text = self.text();
        let cursor = self.cursor();
        let completion = self.type_scope.try_update_value(|scope| {
            scope.draft(fixed, may_start);
            let program = scope.program()?.clone();
            let table = crate::project::knowledge::snapshot(&program.id).map_or_else(
                || program.types.clone(),
                |document| document.types(&program),
            );
            scope.complete(&text, cursor, &table)
        });
        self.completion.set(completion.flatten());
    }

    pub(crate) fn completion_closed(self) {
        if self.completion.with_untracked(Option::is_some) {
            self.completion.set(None);
        }
    }

    /// Replaces the typed word with the active completion.
    pub(crate) fn accept_completion(self) {
        let Some(open) = self.completion.get_untracked() else {
            return;
        };
        self.completion.set(None);
        // Rows found for text that has changed since then are stale.
        if self.text().get(open.replaces.clone()) != Some(open.word.as_str()) {
            return;
        }
        if let Some(handle) = self.editor.get_untracked() {
            let chosen = open.items[open.selected].name.clone();
            handle.command(Command::ReplaceRanges(vec![(open.replaces, chosen)]));
        }
    }

    /// Handles a key before the editor reads it. Returns `true` if the key was handled.
    fn key(self, event: &KeyEvent, modifiers: Modifiers) -> bool {
        // The completion popup handles the keys that drive it first.
        if let Some(open) = self.completion.get_untracked() {
            match &event.key {
                Key::Named(NamedKey::ArrowDown) => {
                    self.completion.set(Some(Completion {
                        selected: (open.selected + 1) % open.items.len(),
                        ..open
                    }));
                    return true;
                }
                Key::Named(NamedKey::ArrowUp) => {
                    self.completion.set(Some(Completion {
                        selected: (open.selected + open.items.len() - 1) % open.items.len(),
                        ..open
                    }));
                    return true;
                }
                Key::Named(NamedKey::Enter | NamedKey::Tab) => {
                    self.accept_completion();
                    return true;
                }
                Key::Named(NamedKey::Escape) => {
                    self.completion.set(None);
                    return true;
                }
                _ => {}
            }
        }
        if command_held(modifiers) && !modifiers.alt() {
            if let Key::Character(text) = &event.key_without_modifiers {
                match text.as_str() {
                    "=" | "+" => {
                        self.zoom_by(Some(1.1), None);
                        return true;
                    }
                    "-" => {
                        self.zoom_by(Some(1.0 / 1.1), None);
                        return true;
                    }
                    "0" => {
                        self.zoom_by(None, None);
                        return true;
                    }
                    "f" | "F" if !modifiers.shift() => {
                        self.open_search();
                        return true;
                    }
                    "z" | "Z" => {
                        self.edit_history(modifiers.shift());
                        return true;
                    }
                    "y" | "Y" if !cfg!(target_os = "macos") => {
                        self.edit_history(true);
                        return true;
                    }
                    _ => {}
                }
            }
            return false;
        }
        match &event.key {
            Key::Named(NamedKey::Backspace) => self.guard_draft_deletion(true),
            Key::Named(NamedKey::Delete) => self.guard_draft_deletion(false),
            Key::Named(NamedKey::Undo) => {
                self.edit_history(false);
                true
            }
            Key::Named(NamedKey::Redo) => {
                self.edit_history(true);
                true
            }
            Key::Named(NamedKey::Enter) => {
                let commits = self.edit.with_untracked(|edit| {
                    edit.as_ref()
                        .is_some_and(|edit| !edit.is_comment() || !modifiers.shift())
                });
                if commits {
                    self.commit_edit();
                }
                commits
            }
            // Escape closes completion (above), then search, and then the draft.
            Key::Named(NamedKey::Escape) => {
                if self.search_open.get_untracked() {
                    self.close_search();
                    true
                } else if self.edit.with_untracked(Option::is_some) {
                    self.cancel_edit();
                    true
                } else {
                    false
                }
            }
            _ => false,
        }
    }

    /// Returns the text offset at window point `(x, y)`, or `None` if outside the code.
    fn offset_at(self, x: f32, y: f32) -> Option<usize> {
        let handle = self.editor.get_untracked()?;
        let offset = handle.byte_for_point(x, y)?;
        // The hit is the nearest place where a caret could go. A point past the end of a line is
        // not on the line.
        let start = handle.point_for_byte(offset)?;
        let end = self
            .text()
            .get(offset..)
            .and_then(|rest| rest.chars().next())
            .filter(|c| *c != '\n')
            .and_then(|c| handle.point_for_byte(offset + c.len_utf8()));
        let on_line = y >= start.y && y <= start.y + start.height;
        let within = end.is_some_and(|end| x <= end.x + 0.5) || x <= start.x + 0.5;
        (on_line && within).then_some(offset)
    }
}

//
// MARK: Code view
//

#[component]
pub(crate) fn Code(model: Decompiler) -> impl IntoView {
    let writing = model.writing.get_value();
    // Theme colours for the semantic styles, read from the computed style.
    let colors = RwSignal::new_local(None::<Vec<Option<zgui::canvas::zgui_color::Color>>>);
    let on_ready: Box<dyn Fn(EditorHandle)> = Box::new(move |handle: EditorHandle| {
        model.editor.set(Some(handle));
    });
    let on_event: Box<dyn Fn(EditorEvent)> = {
        let writing = Rc::clone(&writing);
        Box::new(move |event| match event {
            EditorEvent::Edited { changes, .. } => {
                if writing.get() {
                    return;
                }
                model.edited();
                let inserted = changes
                    .last()
                    .map(|change| change.text.clone())
                    .unwrap_or_default();
                if model.edit.with_untracked(Option::is_some) {
                    model.complete_types(&inserted);
                }
            }
            EditorEvent::SelectionMoved => {
                if !writing.get() {
                    model.selection_moved();
                }
            }
            EditorEvent::Focused => model.focused.set(true),
            EditorEvent::Blurred => {
                model.focused.set(false);
                model.completion_closed();
            }
            EditorEvent::ContextMenu { byte } => model.menu_offset.set(Some(byte)),
            EditorEvent::Scrolled => model.completion_closed(),
        })
    };
    let on_key: KeyFilter = Box::new(move |event, modifiers, _| model.key(event, modifiers));

    // Each effect keeps one part of the editor in step with the model.
    let effects = [
        RenderEffect::new(move |_| {
            let table = colors.with(|colors| colors.as_deref().map(semantic_style::table));
            if let (Some(handle), Some(table)) = (model.editor.get(), table) {
                handle.set_text_styles(table);
            }
        }),
        RenderEffect::new(move |_| {
            let language = model
                .result
                .with(|r| r.as_ref().map(|r| languages::name(&r.language)));
            if let (Some(handle), Some(language)) = (model.editor.get(), language) {
                handle.set_language(Some(language));
            }
        }),
        RenderEffect::new(move |_| {
            let read_only =
                model.saving.get() || (!model.editable() && model.edit.with(Option::is_none));
            if let Some(handle) = model.editor.get() {
                handle.set_edit_options(EditOptions {
                    read_only,
                    ..handle.edit_options()
                });
            }
        }),
        RenderEffect::new(move |_| {
            // Text styles belong to the text, so they are applied again after every change.
            model.text_version.track();
            let Some(handle) = model.editor.get() else {
                return;
            };
            let hovered = model.hovered.with(|h| h.as_ref().map(|h| h.range.clone()));
            let styled = model.spans.with(|spans| {
                model
                    .edit
                    .with(|edit| semantic_style::styled(spans, edit.as_ref(), hovered))
            });
            let rope = model.document.with_value(zgui_editor::Document::rope);
            handle.put_text_styles(0, semantic_style::lines(&rope, &styled));
        }),
        RenderEffect::new(move |_| {
            model.text_version.track();
            let Some(handle) = model.editor.get() else {
                return;
            };
            handle.set_decorations("kirin-selection", model.selection_marks());
            handle.set_decorations("kirin-draft", model.draft_marks());
        }),
        RenderEffect::new(move |_| {
            model.text_version.track();
            let Some(handle) = model.editor.get() else {
                return;
            };
            let marks = if model.search_open.get() {
                let found = search::matches(&model.text(), &model.search_query.get());
                let current = model.selection.with(|(range, _)| range.clone());
                found
                    .into_iter()
                    .map(|range| {
                        let paint = if range == current {
                            "kirin-decompiler-match-current"
                        } else {
                            "kirin-decompiler-match"
                        };
                        Decoration::background(range, paint)
                    })
                    .collect()
            } else {
                Vec::new()
            };
            handle.set_decorations("kirin-search", marks);
        }),
    ];
    on_cleanup_local(move || {
        drop(effects);
        model.editor.set(None);
        model.focused.set(false);
        model.hovered.set(None);
        model.completion.set(None);
    });
    // A remounted view restores the selection left by the previous view.
    let restore = RenderEffect::new(move |done: Option<bool>| {
        if done == Some(true) {
            return true;
        }
        let Some(handle) = model.editor.get() else {
            return false;
        };
        let (range, reversed) = model.selection.get_untracked();
        let writing = model.writing.get_value();
        place_selection(&handle, &writing, range, reversed);
        model.remember_text();
        true
    });
    on_cleanup_local(move || drop(restore));

    let config = EditorConfig {
        blink: true,
        scrolloff: 2,
        focus_on_secondary: true,
        ..EditorConfig::default()
    };
    let pointer = Rc::new(Cell::new((0.0f32, 0.0f32)));
    let on_pointer_down = move |cx: &mut EventCx<'_, events::PointerDown>| {
        if cx.button != Some(PointerButton::Primary) || !command_only(cx.modifiers) {
            return;
        }
        let Some(offset) = model.offset_at(cx.position.x.0, cx.position.y.0) else {
            return;
        };
        // The press is consumed before the editor starts a selection so that the editor does not
        // move the selection before the link is followed.
        if model.follow_reference(offset) {
            cx.prevent_default();
            cx.stop_propagation();
        }
    };
    let on_pointer_move = {
        let pointer = Rc::clone(&pointer);
        move |cx: &mut EventCx<'_, events::PointerMove>| {
            pointer.set((cx.position.x.0, cx.position.y.0));
            let offset = model.offset_at(cx.position.x.0, cx.position.y.0);
            model.hover_reference(offset, command_only(cx.modifiers));
        }
    };
    let on_modifiers = {
        let pointer = Rc::clone(&pointer);
        move |modifiers: Modifiers| {
            let (x, y) = pointer.get();
            let offset = model.offset_at(x, y);
            model.hover_reference(offset, command_only(modifiers));
        }
    };
    let on_key_down = {
        let on_modifiers = on_modifiers.clone();
        move |cx: &mut EventCx<'_, events::KeyDown>| on_modifiers(cx.modifiers)
    };
    let on_key_up = move |cx: &mut EventCx<'_, events::KeyUp>| on_modifiers(cx.modifiers);
    let on_leave = move |_: &mut EventCx<'_, events::PointerLeave>| model.hovered.set(None);
    let on_wheel = {
        let pointer = Rc::clone(&pointer);
        move |cx: &mut EventCx<'_, events::Wheel>| {
            if !command_held(cx.modifiers) {
                return;
            }
            let factor = crate::widgets::wheel::zoom(&cx.delta);
            pointer.set((cx.position.x.0, cx.position.y.0));
            model.zoom_by(Some(factor), Some((cx.position.x.0, cx.position.y.0)));
            cx.prevent_default();
            cx.stop_propagation();
        }
    };
    let on_pinch = {
        let pointer = Rc::clone(&pointer);
        move |cx: &mut EventCx<'_, events::Pinch>| {
            if (**cx).phase == zgui::vocab::PinchPhase::Moved && cx.delta != 0.0 {
                let factor = (1.0 + cx.delta).clamp(0.1, 10.0) as f32;
                pointer.set((cx.position.x.0, cx.position.y.0));
                model.zoom_by(Some(factor), Some((cx.position.x.0, cx.position.y.0)));
            }
            cx.prevent_default();
            cx.stop_propagation();
        }
    };

    view! {
        ContextMenu(on_open_change = UnsyncCallback::new(move |open: bool| {
            if !open {
                model.menu_offset.set(None);
            }
        })) {
            ContextMenuTrigger(class = "kirin-decompiler__menu-area") {
                box(
                    class = "kirin-decompiler__body",
                    attr:data-link = move || model.hovered.with(Option::is_some).then(|| "true".to_owned()),
                    on:pointer_down:capture = on_pointer_down,
                    on:pointer_move = on_pointer_move,
                    on:pointer_leave = on_leave,
                    on:key_down:capture = on_key_down,
                    on:key_up:capture = on_key_up,
                    on:wheel:capture = on_wheel,
                    on:pinch:capture = on_pinch
                ) {
                    Editor(
                        class = "kirin-decompiler__code",
                        document = model.document.get_value(),
                        config = config,
                        registry = languages::registry(),
                        language = model.result.with_untracked(|r| {
                            r.as_ref().map_or("c", |r| languages::name(&r.language)).to_owned()
                        }),
                        autofocus = false,
                        on_ready = on_ready,
                        on_event = on_event,
                        on_key = on_key,
                        style:font-size = move || Some(format!("{}px", CODE_SIZE * model.zoom.get())),
                        a11y:label = tr!("decompiler-code")
                    )
                    CompletionPopup(model = model)
                    ThemeColors(colors = colors)
                }
            }
            ContextMenuContent {
                {menu::render(model.identifier_menu(model.menu_offset.get_untracked().unwrap_or_else(|| model.cursor())))}
                {move || {
                    let workspace = crate::workspace::dock::workspaces::Workspaces::get().frontmost()?;
                    let function = model.result.with_untracked(|r| r.as_ref().map(|r| r.function.virtual_address))?;
                    let subject = kirin_app::extensions::Subject::DecompilerToken(
                        kirin_app::extensions::DecompilerToken {
                            function,
                            address: None,
                            text: String::new(),
                            kind: kirin_app::extensions::DecompilerTokenKind::Other,
                        },
                    );
                    Some(crate::workspace::commands::menus::extension_context_items(
                        workspace,
                        &[(kirin_app::extensions::MenuPlace::Decompiler, subject)],
                    ))
                }}
            }
        }
    }
}

//
// MARK: Marks
//

impl Decompiler {
    /// Returns background marks for the selection.
    ///
    /// When this panel owns the selection, marks the editor's selection while unfocused (since the
    /// editor hides it). Otherwise, marks the program's selection mapped onto the code.
    fn selection_marks(self) -> Vec<Decoration> {
        let app = App::get();
        let current = self.is_current();
        let editing = self.edit.with(Option::is_some);
        let source = self.context.with(|c| c.as_ref().map(|c| c.source));
        let owns = source.is_some_and(|source| {
            app.hub
                .selection_owners
                .with_value(|owners| owners.get(&source) == Some(&self.id))
        });
        let ranges = if owns {
            let focused = self.focused.get();
            let (selected, _) = self.selection.get();
            // The editor hides its selection when focus leaves it, so it is kept as a mark instead.
            if !selected.is_empty() && !focused {
                vec![selected]
            } else {
                Vec::new()
            }
        } else if current && !editing {
            let selection = self
                .context
                .with(|c| c.as_ref().map(|c| c.selection.clone()));
            self.result.with(|result| {
                result
                    .as_ref()
                    .zip(selection)
                    .map(|(r, selection)| r.ranges_for_selection(&selection))
                    .unwrap_or_default()
            })
        } else {
            Vec::new()
        };
        ranges
            .into_iter()
            .map(|range| Decoration::background(range, "kirin-decompiler-selection"))
            .collect()
    }

    /// Returns the decoration marks for the open draft field and its other occurrences.
    fn draft_marks(self) -> Vec<Decoration> {
        self.edit.with(|edit| {
            let Some(edit) = edit else {
                return Vec::new();
            };
            let mut marks = Vec::new();
            for range in &edit.occurrences {
                if let Some(range) = edit.draft.unchanged_range(range.clone()) {
                    marks.push(Decoration::background(
                        range.clone(),
                        "kirin-decompiler-occurrence",
                    ));
                    marks.push(Decoration::underline(
                        range,
                        UnderlineStyle::Straight,
                        "kirin-decompiler-occurrence-line",
                    ));
                }
            }
            marks.push(Decoration::underline(
                edit.draft.range(),
                UnderlineStyle::Straight,
                "kirin-decompiler-draft",
            ));
            marks
        })
    }
}
