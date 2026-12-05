//! Edits names, comments and declarations directly in the decompiler text.
//!
//! Typing in an editable field opens a draft. Committing the draft saves it to the
//! project and decompiles the function again.

mod caret;

use super::*;
use kirin_app::{
    decompile::{
        CommentEdit, DeclarationEdit, LocalCommentEdit, LocalRename, MemberRename, SymbolRename,
        declarations::Region,
        draft::{Draft, FieldKind},
    },
    knowledge::Knowledge,
};
use std::{path::PathBuf, sync::Arc};

/// Open draft in the decompiler text and the snapshot it was started from.
pub(super) struct EditState {
    pub draft: Draft,

    /// Other ranges in the shown code that name the same item as the draft.
    pub occurrences: Vec<std::ops::Range<usize>>,
    target: EditTarget,
    baseline: DecompilerOutput,
    context: kirin_app::context::ProgramContext,
    knowledge: Arc<Knowledge>,
    source: PathBuf,
}

#[derive(Clone)]
struct LocalCommentTarget {
    variable: kirin_core::decompiler::Variable,
    selector: String,
}

/// Project item that a committed draft changes.
#[derive(Clone)]
enum EditTarget {
    /// Prototype or local declaration, edited as text.
    Declaration {
        region: Region,
        display: Box<DecompilerOutput>,
    },
    Function,
    Symbol {
        address: u64,
    },
    Local {
        variable: kirin_core::decompiler::Variable,
        selector: String,
    },

    /// Field of a user structure, named by a member expression.
    Member {
        owner: kirin_core::types::TypeId,
        index: usize,
        /// Name of the owning type when the draft began, shown in the draft title.
        owner_name: String,
        display: Box<DecompilerOutput>,
    },
    Comment {
        address: u64,
        /// If true, the draft adds a comment that did not exist yet.
        introduced: bool,
        /// If true, the draft range includes the comment delimiters around the text.
        delimited: bool,
        local: Option<LocalCommentTarget>,
        /// If true, the comment is the function comment.
        function: bool,
    },
}
impl EditState {
    pub(super) fn is_comment(&self) -> bool {
        matches!(self.target, EditTarget::Comment { .. })
    }

    /// Returns the name of the type that declares the drafted structure member.
    pub(super) fn member_owner(&self) -> Option<String> {
        match &self.target {
            EditTarget::Member { owner_name, .. } => Some(owner_name.clone()),
            _ => None,
        }
    }

    /// Returns whether a declaration draft edits the prototype.
    ///
    /// Returns `None` if the draft is not a declaration.
    pub(super) fn declaration(&self) -> Option<bool> {
        match &self.target {
            EditTarget::Declaration { region, .. } => Some(region.prototype),
            _ => None,
        }
    }
}

impl DecompilerPanel {
    /// Returns `true` if a delete key press must be blocked to keep the draft intact.
    ///
    /// Deletion is blocked while saving, when the selection leaves the draft, or when
    /// an empty selection would delete across the draft boundary.
    pub(super) fn guard_draft_deletion(
        &self,
        backward: bool,
        window: &Window,
        cx: &Context<Self>,
    ) -> bool {
        if !self.editor.focus_handle(cx).is_focused(window) {
            return false;
        }
        let Some(edit) = &self.edit_state else {
            return false;
        };
        let field = edit.draft.range();
        let selection = self.editor.read(cx).selected_range();
        self.saving
            || selection.start < field.start
            || selection.end > field.end
            || (selection.is_empty()
                && if backward {
                    selection.start == field.start
                } else {
                    selection.end == field.end
                })
    }

    /// Undoes or redoes the open draft, or otherwise the last project change.
    pub(super) fn edit_history(&mut self, redo: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.edit_state.is_some() {
            self.replay_edit(redo, window, cx);
            return;
        }
        if !self.editable()
            || self.state.source_closed
            || matches!(self.state.binding, Binding::Pinned { .. })
        {
            return;
        }
        let Some(context) = self.state.retained.clone() else {
            return;
        };

        if !crate::project::knowledge::ready(&context.program.image, cx) {
            return;
        }
        let Some(document) = crate::project::knowledge::snapshot(&context.program.image, cx) else {
            return;
        };

        if redo {
            if document.redo_label().is_some() {
                crate::project::knowledge::redo(context, cx);
            }
        } else if document.undo_label().is_some() {
            crate::project::knowledge::undo(context, cx);
        }
    }

    pub(super) fn replay_edit(&mut self, redo: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let Some(edit) = &mut self.edit_state else {
            return;
        };
        let selection = if redo {
            edit.draft.redo()
        } else {
            edit.draft.undo()
        };
        let Some(selection) = selection else {
            return;
        };
        let text = edit.draft.document();
        self.last_text_selection = selection.clone();
        self.edit_error = None;
        let offset = self.editor.read(cx).scroll_offset();
        self.invalidate_decorations();
        self.editor.update(cx, |editor, cx| {
            editor.set_value(text, window, cx);
            editor.set_selected_range(selection, cx);
            editor.set_scroll_offset(offset, cx);
        });
        self.remember_editor_text(cx);
        cx.notify();
    }

    /// Opens a comment draft at the cursor, inserting `// ` when no comment exists there.
    pub(super) fn begin_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.edit_state.is_some() || self.saving || self.preview.is_some() {
            return;
        }
        let Some(result) = &self.result else {
            return;
        };
        let Some(field) =
            kirin_app::decompile::fields::comment_field(result, self.editor.read(cx).cursor())
        else {
            return;
        };
        let mut text = result.code.clone();
        let position = if field.is_empty() {
            text.insert_str(field.start, "// ");
            field.start + 3
        } else {
            field.end
        };
        let previous = self.last_text_selection.clone();
        self.last_text_selection = field;

        if !self.accept_edit(&text, cx) {
            self.last_text_selection = previous;
            return;
        }
        self.last_text_selection = position..position;
        let offset = self.editor.read(cx).scroll_offset();
        self.invalidate_decorations();
        self.editor.update(cx, |editor, cx| {
            editor.set_value(text, window, cx);
            editor.set_selected_range(position..position, cx);
            editor.set_scroll_offset(offset, cx);
            editor.focus_handle(cx).focus(window, cx);
        });
        self.remember_editor_text(cx);
    }

    /// Accepts `text` as an edit of the shown code and returns `true` on success.
    ///
    /// With an open draft, the edit must stay inside the draft. Otherwise the edit must
    /// fall inside an editable field around the last selection, and a draft is opened
    /// for that field.
    pub(super) fn accept_edit(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        if self.saving {
            return false;
        }
        if let Some(edit) = &mut self.edit_state {
            let accepted = edit.draft.accept_document(text).is_ok();

            if accepted {
                self.edit_error = None;
                cx.notify();
            }
            return accepted;
        }
        if !self.editable()
            || self.state.source_closed
            || matches!(self.state.binding, Binding::Pinned { .. })
        {
            return false;
        }
        let Some(result) = &self.result else {
            return false;
        };
        let Some(context) = self.state.retained.clone() else {
            return false;
        };

        if !crate::project::knowledge::ready(&context.program.image, cx) {
            return false;
        }
        let Some(knowledge) = crate::project::knowledge::snapshot(&context.program.image, cx)
        else {
            return false;
        };

        let selected = &self.last_text_selection;
        let comment = result.comments.iter().find(|field| {
            let range =
                kirin_app::decompile::fields::comment_edit_range(result, field.range.clone());
            range.start <= selected.start && selected.end <= range.end
        });

        let local = self
            .fields
            .iter()
            .find(|field| field.range.start <= selected.start && selected.end <= field.range.end);

        let function = if comment.is_none() && local.is_none() {
            kirin_app::decompile::labels::declaration_name(result)
                .ok()
                .filter(|range| range.start <= selected.start && selected.end <= range.end)
        } else {
            None
        };

        let symbol_fields = if comment.is_none() && local.is_none() && function.is_none() {
            kirin_app::decompile::symbols::fields(result, &context.program, &knowledge)
        } else {
            Vec::new()
        };
        let symbol = symbol_fields
            .iter()
            .find(|field| field.range.start <= selected.start && selected.end <= field.range.end);

        // A member name such as `next` in `list->next`, if a user structure declares it.
        let types = knowledge.types(&context.program);
        let members =
            if comment.is_none() && local.is_none() && function.is_none() && symbol.is_none() {
                kirin_app::decompile::members::members(result, &types, context.program.layout)
            } else {
                Vec::new()
            };
        let member = members.iter().find(|member| {
            member.range.start <= selected.start && selected.end <= member.range.end
        });

        let new_function =
            kirin_app::decompile::fields::starts_function_comment(result, selected.clone(), text);
        let new_local =
            kirin_app::decompile::fields::starts_local_comment(result, selected.clone(), text);

        // A declaration region accepts typing anywhere inside it, unless the typing
        // starts a comment.
        let regions = if comment.is_none() {
            kirin_app::decompile::declarations::regions(result)
        } else {
            Vec::new()
        };
        let region = regions
            .into_iter()
            .find(|region| region.range.start <= selected.start && selected.end <= region.range.end)
            .filter(|_| {
                !new_function
                    && new_local.is_none()
                    && kirin_app::decompile::fields::starts_comment(result, selected.clone(), text)
                        .is_none()
            });

        let new_address = if new_function || new_local.is_some() {
            Some(result.function.virtual_address)
        } else if comment.is_none() && local.is_none() {
            kirin_app::decompile::fields::starts_comment(result, selected.clone(), text)
        } else {
            None
        };

        let (range, kind) = if let Some(comment) = comment {
            (
                kirin_app::decompile::fields::comment_edit_range(result, comment.range.clone()),
                FieldKind::Comment,
            )
        } else if let Some(region) = &region {
            (region.range.clone(), FieldKind::Declaration)
        } else if let Some(local) = local {
            (local.range.clone(), FieldKind::Name)
        } else if let Some(function) = &function {
            (function.clone(), FieldKind::Label)
        } else if let Some(symbol) = symbol {
            (symbol.range.clone(), FieldKind::Label)
        } else if let Some(member) = member {
            (member.range.clone(), FieldKind::Name)
        } else if new_address.is_some() {
            (selected.clone(), FieldKind::Comment)
        } else {
            return false;
        };

        let Ok(mut draft) = Draft::new(&result.code, range.clone(), kind) else {
            return false;
        };

        if draft.accept_document(text).is_err() {
            return false;
        }

        let Some(baseline) = self.baseline.clone() else {
            return false;
        };
        let source = panel_hub::hub(cx)
            .read(cx)
            .views
            .get(&context.source)
            .and_then(|view| view.upgrade())
            .and_then(|view| view.read(cx).source().cloned());
        let Some(source) = source else {
            return false;
        };

        let target = if let Some(comment) = comment {
            // A comment is editable here only if the shown text matches the saved text.
            // Text with escaped delimiters differs, and the draft would lose its original
            // spelling, so it stays editable through the program comment editor.
            let local_comment =
                if let kirin_core::decompiler::CommentKind::Local { selector } = &comment.kind {
                    let Ok(records) = knowledge.local_comments(&baseline.function) else {
                        return false;
                    };
                    let Some(record) = records.iter().find(|record| &record.selector == selector)
                    else {
                        return false;
                    };
                    let Some(index) = record.resolve(&baseline) else {
                        return false;
                    };

                    if record.text != result.code[comment.range.clone()] {
                        return false;
                    }
                    Some(LocalCommentTarget {
                        variable: baseline.variables[index].clone(),
                        selector: selector.clone(),
                    })
                } else {
                    if knowledge.value(
                        &context.program.location(comment.address),
                        if comment.kind == kirin_core::decompiler::CommentKind::Function {
                            kirin_app::knowledge::Property::FunctionComment
                        } else {
                            kirin_app::knowledge::Property::Comment
                        },
                    ) != Some(&result.code[comment.range.clone()])
                    {
                        return false;
                    }
                    None
                };
            EditTarget::Comment {
                address: comment.address,
                introduced: false,
                delimited: range != comment.range,
                local: local_comment,
                function: comment.kind == kirin_core::decompiler::CommentKind::Function,
            }
        } else if let Some(region) = region.clone() {
            EditTarget::Declaration {
                region,
                display: Box::new(result.clone()),
            }
        } else if let Some(field) = new_local {
            let Some(displayed) = self
                .fields
                .iter()
                .find(|candidate| candidate.variable == field.variable)
            else {
                return false;
            };
            let Ok((variable, selector)) =
                kirin_app::decompile::fields::original_local(&baseline, result, displayed)
            else {
                return false;
            };
            let Ok(records) = knowledge.local_comments(&baseline.function) else {
                return false;
            };

            if records.iter().any(|record| record.selector == selector) {
                return false;
            }
            EditTarget::Comment {
                address: variable
                    .addresses
                    .first()
                    .copied()
                    .unwrap_or(baseline.function.virtual_address),
                introduced: true,
                delimited: false,
                function: false,
                local: Some(LocalCommentTarget { variable, selector }),
            }
        } else if let Some(address) = new_address {
            if knowledge
                .value(
                    &context.program.location(address),
                    if new_function {
                        kirin_app::knowledge::Property::FunctionComment
                    } else {
                        kirin_app::knowledge::Property::Comment
                    },
                )
                .is_some()
            {
                return false;
            }
            EditTarget::Comment {
                address,
                introduced: true,
                delimited: false,
                local: None,
                function: new_function,
            }
        } else if function.is_some() {
            EditTarget::Function
        } else if let Some(symbol) = symbol {
            EditTarget::Symbol {
                address: symbol.address,
            }
        } else if let Some(member) = member {
            EditTarget::Member {
                owner: member.owner,
                index: member.index,
                owner_name: types
                    .get(member.owner)
                    .map(|def| def.name.clone())
                    .unwrap_or_default(),
                display: Box::new(result.clone()),
            }
        } else {
            let field = local.expect("local field was resolved");
            let Ok((variable, selector)) =
                kirin_app::decompile::fields::original_local(&baseline, result, field)
            else {
                return false;
            };
            EditTarget::Local { variable, selector }
        };

        // Uses of the declared variables outside the declaration region.
        let region_occurrences = region.as_ref().map(|region| {
            self.fields
                .iter()
                .filter(|field| {
                    region
                        .fields
                        .iter()
                        .flatten()
                        .any(|declared| declared.variable == field.variable)
                        && (field.range.end <= region.range.start
                            || field.range.start >= region.range.end)
                })
                .map(|field| field.range.clone())
                .collect::<Vec<_>>()
        });
        self.edit_state = Some(EditState {
            occurrences: region_occurrences.unwrap_or_else(|| {
                local
                    .filter(|_| comment.is_none())
                    .map(|local| {
                        self.fields
                            .iter()
                            .filter(|field| {
                                field.variable == local.variable && field.range != local.range
                            })
                            .map(|field| field.range.clone())
                            .collect()
                    })
                    .or_else(|| {
                        member.map(|member| {
                            members
                                .iter()
                                .filter(|other| {
                                    other.owner == member.owner
                                        && other.index == member.index
                                        && other.range != member.range
                                })
                                .map(|other| other.range.clone())
                                .collect()
                        })
                    })
                    .unwrap_or_else(|| {
                        symbol
                            .map(|symbol| {
                                symbol_fields
                                    .iter()
                                    .filter(|other| {
                                        other.address == symbol.address
                                            && other.range != symbol.range
                                    })
                                    .map(|other| other.range.clone())
                                    .collect()
                            })
                            .unwrap_or_default()
                    })
            }),
            draft,
            target,
            baseline,
            context,
            knowledge,
            source,
        });
        self.edit_error = None;
        panel_hub::hub(cx).update(cx, |hub, cx| {
            hub.annotation_drafts.insert(self.id);
            cx.notify();
        });
        cx.notify();
        true
    }

    pub(super) fn cancel_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let Some(edit) = self.edit_state.take() else {
            return;
        };
        let position = edit.draft.range().start;
        let offset = self.editor.read(cx).scroll_offset();
        self.last_text_selection = position..position;
        self.invalidate_decorations();
        self.editor.update(cx, |editor, cx| {
            editor.set_value(edit.draft.cancel(), window, cx);
            editor.set_selected_range(position..position, cx);
            editor.set_scroll_offset(offset, cx);
        });
        self.remember_editor_text(cx);
        self.edit_error = None;
        panel_hub::hub(cx).update(cx, |hub, cx| {
            hub.annotation_drafts.remove(&self.id);
            cx.notify();
        });
        cx.notify();
    }

    /// Saves the open draft and shows the decompiled result.
    ///
    /// An unchanged draft is closed without saving. After saving, the caret returns to
    /// the edited name or comment in the new output.
    pub(super) fn commit_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let Some(edit) = &self.edit_state else {
            return;
        };

        if !edit.draft.changed() {
            let selection = (!edit.is_comment()).then(|| {
                (
                    self.editor.read(cx).selected_range(),
                    self.editor.read(cx).is_selection_reversed(),
                )
            });
            self.cancel_edit(window, cx);

            if let Some((selection, reversed)) = selection {
                self.last_text_selection = selection.clone();
                self.editor.update(cx, |editor, cx| {
                    editor.set_selected_range_with_direction(selection, reversed, cx);
                });
            }
            return;
        }
        if let Err(error) = edit.draft.validate_commit() {
            self.edit_error = Some(error.into());
            cx.notify();
            return;
        }

        let source = edit.source.clone();
        let program = edit.context.program.clone();
        let knowledge = edit.knowledge.clone();
        let baseline = edit.baseline.clone();
        let target = edit.target.clone();
        let local_identity = match &target {
            EditTarget::Local { variable, selector } => Some((variable.clone(), selector.clone())),
            _ => None,
        };
        let function_name = matches!(target, EditTarget::Function);
        let declaration = matches!(target, EditTarget::Declaration { .. });
        let symbol_address = match target {
            EditTarget::Symbol { address } => Some(address),
            _ => None,
        };
        let member_field = match target {
            EditTarget::Member { owner, index, .. } => Some((owner, index)),
            _ => None,
        };
        let comment_address = match target {
            EditTarget::Comment { address, .. } => Some(address),
            _ => None,
        };
        let comment_kind = match &target {
            EditTarget::Comment {
                local: Some(local), ..
            } => kirin_core::decompiler::CommentKind::Local {
                selector: local.selector.clone(),
            },
            EditTarget::Comment { function: true, .. } => {
                kirin_core::decompiler::CommentKind::Function
            }
            _ => kirin_core::decompiler::CommentKind::Statement,
        };

        let name = if matches!(
            target,
            EditTarget::Comment {
                introduced: true,
                ..
            }
        ) {
            kirin_app::decompile::fields::new_comment_text(edit.draft.value()).to_owned()
        } else if matches!(
            target,
            EditTarget::Comment {
                delimited: true,
                ..
            }
        ) {
            kirin_app::decompile::fields::block_comment_text(edit.draft.value()).to_owned()
        } else {
            edit.draft.value().to_owned()
        };

        let position = edit.draft.range().start;
        let name_selection = (!edit.is_comment())
            .then(|| {
                caret::Selection::capture(
                    edit.draft.value(),
                    edit.draft.range(),
                    self.editor.read(cx).selected_range(),
                    self.editor.read(cx).is_selection_reversed(),
                )
            })
            .flatten();

        let offset = self.editor.read(cx).scroll_offset();
        let image = program.image.clone();
        let request = DecompileRequest::default();
        self.pending = Some(request.clone());
        self.saving = true;
        self.edit_error = None;
        panel_hub::activity(
            self.id,
            Some(if declaration {
                "Saving declaration…".into()
            } else if comment_address.is_some() {
                "Saving comment…".into()
            } else if symbol_address.is_some() {
                "Saving symbol name…".into()
            } else if member_field.is_some() {
                "Saving field name…".into()
            } else if function_name {
                "Saving function name…".into()
            } else {
                "Saving local name…".into()
            }),
            cx,
        );

        let work = cx.background_executor().spawn(async move {
            let result = match target {
                EditTarget::Declaration { region, display } => request.edit_declaration(
                    &source,
                    &program,
                    &knowledge,
                    DeclarationEdit {
                        baseline: &baseline,
                        display: &display,
                        region: &region,
                        text: &name,
                    },
                ),
                EditTarget::Function => {
                    request.rename_function(&source, &program, &knowledge, &baseline, &name)
                }
                EditTarget::Symbol { address } => request.rename_symbol(
                    &source,
                    &program,
                    &knowledge,
                    SymbolRename {
                        baseline: &baseline,
                        address,
                        name: &name,
                    },
                ),
                EditTarget::Member {
                    owner,
                    index,
                    display,
                    ..
                } => request.rename_member(
                    &source,
                    &program,
                    &knowledge,
                    MemberRename {
                        baseline: &baseline,
                        display: &display,
                        owner,
                        index,
                        name: &name,
                    },
                ),
                EditTarget::Local { variable, selector } => request.rename_local(
                    &source,
                    &program,
                    &knowledge,
                    LocalRename {
                        baseline: &baseline,
                        variable: &variable,
                        selector: &selector,
                        name: &name,
                    },
                ),
                EditTarget::Comment {
                    local: Some(local), ..
                } => request.edit_local_comment(
                    &source,
                    &program,
                    &knowledge,
                    LocalCommentEdit {
                        baseline: &baseline,
                        variable: &local.variable,
                        selector: &local.selector,
                        text: &name,
                    },
                ),
                EditTarget::Comment { function: true, .. } => {
                    request.edit_function_comment(&source, &program, &knowledge, &baseline, &name)
                }
                EditTarget::Comment { address, .. } => request.edit_comment(
                    &source,
                    &program,
                    &knowledge,
                    CommentEdit {
                        baseline: &baseline,
                        address,
                        text: &name,
                    },
                ),
            };
            result.map(|(knowledge, output)| {
                let spans = semantic_style::spans(&output.display, Some(&program));
                (knowledge, output, spans)
            })
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;

            let _ = this.update_in(cx, |this, window, cx| {
                this.pending = None;
                this.saving = false;
                panel_hub::activity(this.id, None, cx);

                match result {
                    Err(error) => this.edit_error = Some(error),
                    Ok((knowledge, output, spans)) => {
                        let local_range =
                            local_identity.as_ref().and_then(|(variable, selector)| {
                                kirin_app::decompile::fields::local_fields(&output.display)
                                    .ok()?
                                    .into_iter()
                                    .filter(|field| {
                                        kirin_app::decompile::fields::original_local(
                                            &output.baseline,
                                            &output.display,
                                            field,
                                        )
                                        .is_ok_and(
                                            |(original, original_selector)| {
                                                original == *variable
                                                    && original_selector == *selector
                                            },
                                        )
                                    })
                                    .min_by_key(|field| field.range.start.abs_diff(position))
                                    .map(|field| field.range)
                            });

                        let symbol_range = symbol_address.and_then(|address| {
                            let program = &this.state.retained.as_ref()?.program;
                            kirin_app::decompile::symbols::fields(
                                &output.display,
                                program,
                                &knowledge,
                            )
                            .into_iter()
                            .filter(|field| field.address == address)
                            .min_by_key(|field| field.range.start.abs_diff(position))
                            .map(|field| field.range)
                        });

                        let member_range = member_field.and_then(|(owner, index)| {
                            let program = &this.state.retained.as_ref()?.program;
                            kirin_app::decompile::members::members(
                                &output.display,
                                &knowledge.types(program),
                                program.layout,
                            )
                            .into_iter()
                            .filter(|member| member.owner == owner && member.index == index)
                            .min_by_key(|member| member.range.start.abs_diff(position))
                            .map(|member| member.range)
                        });

                        this.annotation_revision = Some(knowledge.revision());
                        crate::project::knowledge::finish(&image, Ok(knowledge), false, cx);
                        this.fields = kirin_app::decompile::fields::local_fields(&output.display)
                            .unwrap_or_default();

                        let function_range = function_name
                            .then(|| {
                                kirin_app::decompile::labels::declaration_name(&output.display).ok()
                            })
                            .flatten();
                        let name_range = function_range
                            .or(symbol_range)
                            .or(member_range)
                            .or(local_range);

                        let restored_selection = name_selection.as_ref().and_then(|selection| {
                            selection
                                .restore(&output.display.code, name_range.clone()?)
                                .map(|range| (range, selection.reversed))
                        });
                        let position = name_range
                            .map(|range| range.start)
                            .or_else(|| {
                                comment_address.and_then(|address| {
                                    output
                                        .display
                                        .comments
                                        .iter()
                                        .find(|c| c.address == address && c.kind == comment_kind)
                                        .map(|c| c.range.start)
                                })
                            })
                            .unwrap_or_else(|| {
                                if local_identity.is_some() || declaration {
                                    let mut position = position.min(output.display.code.len());

                                    while !output.display.code.is_char_boundary(position) {
                                        position -= 1;
                                    }
                                    return position;
                                }
                                this.fields
                                    .iter()
                                    .min_by_key(|f| f.range.start.abs_diff(position))
                                    .map_or(0, |f| f.range.start)
                            });

                        let (selection, reversed) =
                            restored_selection.unwrap_or((position..position, false));
                        this.last_text_selection = selection.clone();
                        this.editor.update(cx, |editor, cx| {
                            editor.set_value(output.display.code.clone(), window, cx);
                            editor.set_selected_range_with_direction(selection, reversed, cx);
                            editor.set_scroll_offset(offset, cx);
                        });
                        this.remember_editor_text(cx);
                        this.semantic_spans = spans;
                        this.invalidate_decorations();

                        publish_signature(&output.display, cx);
                        this.type_scope.borrow_mut().show(
                            this.state
                                .retained
                                .as_ref()
                                .map(|context| context.program.clone()),
                            &output.display,
                        );
                        this.result = Some(output.display);
                        this.baseline = Some(output.baseline);
                        this.edit_state = None;

                        panel_hub::hub(cx).update(cx, |hub, cx| {
                            hub.annotation_drafts.remove(&this.id);
                            cx.notify();
                        });
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
