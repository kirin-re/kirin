use crate::panel_hub;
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
use kirin_application::{context::BoundContext, decompile::DecompileRequest, navigation::Binding};
use kirin_domain::pseudocode::Pseudocode;
mod editing;
mod identifier_menu;
mod reference_navigation;
mod semantic_style;

pub(super) fn init(cx: &mut App) {
    cx.bind_keys([KeyBinding::new(
        "ctrl-shift-z",
        gpui_kit::component::input::Redo,
        Some("Decompiler"),
    )]);
}

pub struct PseudocodePanel {
    semantic_spans: Vec<semantic_style::Span>,
    reference_navigation: reference_navigation::State,
    fields: Vec<kirin_application::decompile::fields::LocalField>,
    edit_state: Option<editing::EditState>,
    edit_error: Option<String>,
    saving: bool,
    id: u64,
    state: BoundContext,
    editor: Entity<EditorState>,
    decorations: TextDecorationCollection,
    result: Option<Pseudocode>,
    baseline: Option<Pseudocode>,
    annotation_revision: Option<u64>,
    key: Option<(String, u64, u64)>,
    pending: Option<DecompileRequest>,
    generation: u64,
    valid: bool,
    status: String,
    warnings_open: bool,
    synced_selection: Option<(u64, kirin_domain::Selection, Option<u64>)>,
    last_text_selection: std::ops::Range<usize>,
}
impl PseudocodePanel {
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
        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .replaceable(false)
                .language("c")
                .line_number(true)
                .soft_wrap(false)
        });
        cx.subscribe_in(
            &editor,
            window,
            |this, editor, event: &gpui_kit::component::input::InputEvent, window, cx| {
                if matches!(event, gpui_kit::component::input::InputEvent::Change) {
                    let text = editor.read(cx).value().to_string();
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
                }
            },
        )
        .detach();
        cx.observe_in(&editor, window, |this, editor, window, cx| {
            let expected = this
                .edit_state
                .as_ref()
                .map(|edit| edit.draft.document())
                .or_else(|| this.result.as_ref().map(|result| result.code.clone()));
            if expected
                .as_deref()
                .is_some_and(|expected| editor.read(cx).value() != expected)
            {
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
                // Resolve again: a source may have changed since the last render.
                this.state.refresh(&hub.sources, &hub.contexts, 1);
                if let (Some(result), Some(context)) = (&this.result, &this.state.retained)
                    && result.function.image == context.program.image
                    && result.revision == context.program.revision
                    && kirin_application::decompile::function_for_address(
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
                    let selection = kirin_application::decompile::selection_for_text(
                        result,
                        &context.program,
                        text_selection,
                    )
                    .unwrap_or_else(|| {
                        kirin_domain::Selection::Object(context.program.location(context.address()))
                    });
                    this.synced_selection =
                        Some((context.source, selection.clone(), Some(this.id)));
                    view.update(cx, |view, cx| view.sync_selection(selection, this.id, cx));
                }
            }
            cx.notify();
        })
        .detach();
        let decorations = editor.update(cx, |state, cx| {
            state.create_decorations_collection(vec![], cx)
        });
        Self {
            semantic_spans: vec![],
            reference_navigation: reference_navigation::State::default(),
            fields: vec![],
            edit_state: None,
            edit_error: None,
            saving: false,
            id: kirin_application::identity::allocate(),
            state: BoundContext {
                binding,
                ..Default::default()
            },
            editor,
            decorations,
            result: None,
            baseline: None,
            annotation_revision: None,
            key: None,
            pending: None,
            generation: 0,
            valid: false,
            warnings_open: false,
            synced_selection: None,
            last_text_selection: 0..0,
            status: "Select a function in a program view.".into(),
        }
    }
    pub fn restore(value: &serde_json::Value, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let binding =
            serde_json::from_value(value["binding"].clone()).unwrap_or(Binding::FollowActive);
        let mut panel = Self::new(binding, window, cx);
        panel.id = kirin_application::identity::restore(value["id"].as_u64());
        panel
    }
    fn refresh(&mut self, retry: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.edit_state.is_some() {
            return;
        }
        let hub = panel_hub::hub(cx);
        let hub = hub.read(cx);
        let previous_source = self.state.retained.as_ref().map(|context| context.source);
        self.state.refresh(&hub.sources, &hub.contexts, 1);
        let context = self.state.retained.clone();
        let knowledge = context.as_ref().and_then(|c| {
            hub.knowledge
                .get(&c.program.image)
                .and_then(|state| state.document.clone())
        });
        let annotation_revision = knowledge.as_ref().map(|knowledge| knowledge.revision());
        let key = context.as_ref().and_then(|c| {
            kirin_application::decompile::function_for_address(
                &c.program,
                c.address(),
                self.result
                    .as_ref()
                    .filter(|_| previous_source == Some(c.source)),
                hub.selection_owners.get(&c.source) == Some(&self.id),
            )
            .map(|entry| (c.program.image.clone(), c.program.revision, entry))
        });
        if self.key == key && self.annotation_revision == annotation_revision && !retry {
            return;
        }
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
            self.baseline = None;
            self.editor
                .update(cx, |editor, cx| editor.set_value("", window, cx));
            self.status = "No function pseudocode applies at this location.".into();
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
            self.status = if self.result.is_some() {
                "Source binary unavailable; retained text may be stale. Reopen the source to retry."
            } else {
                "Source binary unavailable. Open a binary to decompile this function."
            }
            .into();
            return;
        };
        self.status.clear();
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
            request.run_with_knowledge(&source, &context.program, function, knowledge.as_deref())
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.generation != generation { return; }
                this.pending = None;
                panel_hub::activity(this.id, None, cx);
                match result {
                    Ok(result) => {
                        this.baseline = Some(result.baseline);
                        let result = result.display;
                        this.fields = kirin_application::decompile::fields::local_fields(&result).unwrap_or_default();
                        let retained_viewport = this.result.as_ref()
                            .filter(|previous| previous.function == result.function)
                            .map(|previous| {
                                let editor = this.editor.read(cx);
                                let cursor = editor.cursor();
                                let position = previous.addresses_for_selection(cursor..cursor)
                                    .into_iter().find_map(|address| result.mapped_ranges(address).first().map(|r| r.start))
                                    .unwrap_or_else(|| {
                                        let mut position = cursor.min(result.code.len());
                                        while !result.code.is_char_boundary(position) { position -= 1; }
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
                        this.status = "Line mappings may represent several instructions; select text to inspect mapped addresses.".into();
                        this.semantic_spans = semantic_style::spans(&result, this.state.retained.as_ref().map(|context| context.program.as_ref()));
                        this.result = Some(result);
                        this.valid = true;
                        if retained_viewport.is_none() {
                            this.synced_selection = None;
                        }
                    }
                    Err(error) => {
                        this.status = format!("Decompilation failed: {error}{}", if this.result.is_some() { " (displayed text is stale)" } else { "" });
                    }
                }
                cx.notify();
            });
        }).detach();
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
impl Focusable for PseudocodePanel {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.editor.focus_handle(cx)
    }
}
impl EventEmitter<PanelEvent> for PseudocodePanel {}
impl BasePanel for PseudocodePanel {
    fn closable(&self, _: &App) -> bool {
        self.edit_state.is_none()
    }
    fn panel_name(&self) -> &'static str {
        "kirin.pseudocode"
    }
    fn dump(&self, _: &App) -> PanelState {
        let mut state = PanelState::new("kirin.pseudocode");
        state.info = PanelInfo::panel(
            serde_json::json!({"version":1,"id":self.id,"binding":self.state.binding}),
        );
        state
    }
}
impl Panel for PseudocodePanel {
    fn dropdown_menu(
        &mut self,
        menu: gpui_kit::component::menu::PopupMenu,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::component::menu::PopupMenu {
        if self.edit_state.is_some() {
            return menu.item(PopupMenuItem::new("Save or cancel the edit first").disabled(true));
        }
        crate::source_menu::source_menu(menu, &self.state, cx, |this, mode, cx| {
            mode.apply(&mut this.state);
            panel_hub::notify_session(cx);
            cx.notify();
        })
    }

    fn title(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::dock_skin::panel_title(
            "Decompiler",
            self.result
                .as_ref()
                .map(|r| format!(": {}", r.name))
                .unwrap_or_default(),
            cx,
        )
        .child(crate::source_menu::binding_toggle(
            &self.state,
            self.edit_state.is_none(),
            cx,
            |this, mode, cx| {
                mode.apply(&mut this.state);
                panel_hub::notify_session(cx);
                cx.notify();
            },
        ))
    }
}
impl Render for PseudocodePanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
            // The toolkit hides native selection when focus leaves the editor/window.
            // Retain it as a decoration then, but never paint both highlights together.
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
        let mut decorations =
            semantic_style::decorations(&self.semantic_spans, self.edit_state.as_ref(), cx);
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
        self.decorations.set(decorations, cx);
        let source_available = self.state.retained.as_ref().is_some_and(|context| {
            panel_hub::hub(cx)
                .read(cx)
                .views
                .get(&context.source)
                .and_then(|view| view.upgrade())
                .is_some_and(|view| view.read(cx).source().is_some())
        });
        let addresses = if current && self.edit_state.is_none() {
            self.result
                .as_ref()
                .map(|result| result.addresses_for_selection(self.editor.read(cx).selected_range()))
                .unwrap_or_default()
        } else {
            vec![]
        };
        let has_addresses = !addresses.is_empty();
        let source_open = !self.state.source_closed;
        let weak = cx.entity().downgrade();
        let address_menu = Button::new("mapped-instructions")
            .small().ghost()
            .label(format!("Instructions ({})", addresses.len()))
            .child(Icon::new(IconName::ChevronDown).size_3())
            .disabled(!has_addresses || !source_open)
            .tooltip("Instructions mapped to the selected text or cursor line; a line may map to several instructions")
            .dropdown_menu(move |mut menu, _, _| {
                for &address in &addresses {
                    let weak = weak.clone();
                    menu = menu.item(PopupMenuItem::new(format!("0x{address:x}"))
                        .on_click(move |_, _, cx| {
                            let _ = weak.update(cx, |this, cx| {
                                if !this.is_current() { return; }
                                if let Some(context) = &this.state.retained {
                                    panel_hub::hub(cx).update(cx, |_, cx| cx.emit(panel_hub::RevealProgram {
                                        source: context.source,
                                        address,
                                    }));
                                }
                            });
                        }));
                }
                menu
            });
        let warning_count = self
            .result
            .as_ref()
            .map_or(0, |result| result.warnings.len());
        let mut body = div()
            .key_context("Decompiler")
            .capture_action(cx.listener(
                |this, action: &identifier_menu::RenameIdentifier, window, cx| {
                    this.rename_identifier(action, window, cx);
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
                    .content(address_menu)
                    .child(
                        Button::new("decompiler-comment")
                            .small()
                            .ghost()
                            .icon(gpui_kit::assets::IconName::MessageSquare)
                            .accessibility_label("Edit statement comment")
                            .tooltip("Add or edit statement comment")
                            .disabled(
                                !current
                                    || !source_available
                                    || self.edit_state.is_some()
                                    || matches!(self.state.binding, Binding::Pinned { .. })
                                    || self
                                        .result
                                        .as_ref()
                                        .and_then(|result| {
                                            kirin_application::decompile::fields::comment_field(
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
                                "Close search · Esc"
                            } else {
                                "Find in decompiled text · Ctrl+F"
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
        if !current && !self.status.is_empty() && self.edit_state.is_none() {
            body = body.child(
                div()
                    .px_2()
                    .py_1()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(self.status.clone()),
            );
        }
        if self.state.source_closed {
            body = body.child(
                div()
                    .px_2()
                    .py_1()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(if matches!(self.state.binding, Binding::Pinned { .. }) {
                        "Source closed. Activate a program and choose Follow program view to reconnect."
                    } else {
                        "Source closed. Activate a program to reconnect."
                    }),
            );
        }
        let menu_view = cx.entity().downgrade();
        body.when(self.result.is_some(), |body| {
            body.child(
                div()
                    .flex_1()
                    .min_h_0()
                    .font_family("Noto Sans Mono")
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
                    .capture_any_mouse_down(cx.listener(|this, event, window, cx| {
                        this.follow_reference(event, window, cx);
                    }))
                    .child(
                        Editor::new(&self.editor)
                            .context_menu(move |menu, _, cx| {
                                if let Some(view) = menu_view.upgrade() {
                                    view.read(cx).identifier_menu(menu, cx)
                                } else {
                                    menu
                                }
                            })
                            .readonly(self.saving || (!current && self.edit_state.is_none()))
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
                                    .tooltip("Cancel · Esc")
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
                                        "Save · Enter; new line · Shift+Enter"
                                    } else {
                                        "Save · Enter"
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
