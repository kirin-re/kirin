//! Editing directly in the code.
//!
//! Typing on a name, a comment or a declaration opens a draft for it. Enter saves the draft as one
//! undo step, and Escape cancels it.

mod caret;
mod commit;

use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

use kirin_app::context::ProgramContext;
use kirin_app::decompile::{self, declarations::Region, draft::Draft, draft::FieldKind};
use kirin_app::knowledge::{Knowledge, Property};
use kirin_core::decompiler::{CommentKind, DecompilerOutput, Variable};
use kirin_core::types::TypeId;
use zgui::prelude::*;

use crate::panels::decompiler::model::Decompiler;
use crate::panels::decompiler::refresh::floor_char_boundary;
use crate::project::knowledge;

#[derive(Clone)]
pub(crate) struct EditState {
    pub draft: Draft,
    /// Other places the edited name is printed, which follow the draft.
    pub occurrences: Vec<Range<usize>>,
    target: EditTarget,
    baseline: DecompilerOutput,
    context: ProgramContext,
    knowledge: Arc<Knowledge>,
    source: PathBuf,
}

#[derive(Clone)]
struct LocalCommentTarget {
    variable: Variable,
    selector: String,
}

#[derive(Clone)]
enum EditTarget {
    /// A prototype or local declaration, edited as text.
    Declaration {
        region: Region,
        display: Box<DecompilerOutput>,
    },
    Function,
    Symbol {
        address: u64,
    },
    Local {
        variable: Variable,
        selector: String,
    },
    /// A field of a user structure, named by a member expression.
    Member {
        owner: TypeId,
        index: usize,
        /// Name of the type when the draft began. The draft's title shows it.
        owner_name: String,
        display: Box<DecompilerOutput>,
    },
    Comment {
        address: u64,
        introduced: bool,
        delimited: bool,
        /// Column at which the comment opens, to which its continuation lines are indented.
        /// Zero for a new comment.
        column: usize,
        local: Option<LocalCommentTarget>,
        function: bool,
    },
}

impl EditState {
    pub(crate) fn is_comment(&self) -> bool {
        matches!(self.target, EditTarget::Comment { .. })
    }

    /// Returns the name of the type declaring a structure member's draft.
    pub(crate) fn member_owner(&self) -> Option<String> {
        match &self.target {
            EditTarget::Member { owner_name, .. } => Some(owner_name.clone()),
            _ => None,
        }
    }

    /// Returns `Some(true)` for a prototype draft, `Some(false)` for a local, and `None` otherwise.
    pub(crate) fn declaration(&self) -> Option<bool> {
        match &self.target {
            EditTarget::Declaration { region, .. } => Some(region.prototype),
            _ => None,
        }
    }

    /// Returns the title the draft bar shows for the edit.
    pub(crate) fn title(&self) -> String {
        if self.is_comment() {
            "Editing comment".into()
        } else if let Some(prototype) = self.declaration() {
            if prototype {
                "Editing the prototype".into()
            } else {
                format!("Editing {}", self.draft.original_value())
            }
        } else if let Some(owner) = self.member_owner() {
            format!("Renaming field {owner}.{}", self.draft.original_value())
        } else {
            format!("Renaming {}", self.draft.original_value())
        }
    }
}

impl Decompiler {
    /// Returns true if a deletion at the editor's selection would reach outside the open draft.
    ///
    /// Such a deletion must not reach the code. `backward` is true for Backspace.
    pub(crate) fn guard_draft_deletion(self, backward: bool) -> bool {
        if !self.focused.get_untracked() {
            return false;
        }
        let selection = self.selection.with_untracked(|(range, _)| range.clone());
        self.edit.with_untracked(|edit| {
            let Some(edit) = edit else {
                return false;
            };
            let field = edit.draft.range();
            self.saving.get_untracked()
                || selection.start < field.start
                || selection.end > field.end
                || (selection.is_empty()
                    && if backward {
                        selection.start == field.start
                    } else {
                        selection.end == field.end
                    })
        })
    }

    /// Undoes in the editor, or redoes when `redo` is true.
    ///
    /// While a draft is open, the draft's history is used. Otherwise, the project's history is
    /// used.
    pub(crate) fn edit_history(self, redo: bool) {
        if self.edit.with_untracked(Option::is_some) {
            self.replay_edit(redo);
            return;
        }
        if !self.editable_untracked() || self.source_closed.get_untracked() || self.pinned() {
            return;
        }
        let Some(context) = self.context.get_untracked() else {
            return;
        };
        let Some(document) = knowledge::document(&context.program.image) else {
            return;
        };
        if redo {
            if document.redo_label().is_some() {
                knowledge::redo(&context);
            }
        } else if document.undo_label().is_some() {
            knowledge::undo(&context);
        }
    }

    fn replay_edit(self, redo: bool) {
        if self.saving.get_untracked() {
            return;
        }
        let replayed = self
            .edit
            .try_update(|edit| {
                let edit = edit.as_mut()?;
                let selection = if redo {
                    edit.draft.redo()
                } else {
                    edit.draft.undo()
                }?;
                Some((edit.draft.document(), selection))
            })
            .flatten();
        let Some((text, selection)) = replayed else {
            return;
        };
        self.edit_error.set(None);
        self.show_text(&text, selection, false);
    }

    /// Opens the comment of the statement at the caret, or starts one at its end.
    pub(crate) fn begin_comment(self) {
        if self.edit.with_untracked(Option::is_some)
            || self.saving.get_untracked()
            || self.preview.with_untracked(Option::is_some)
        {
            return;
        }
        let Some(result) = self.result.get_untracked() else {
            return;
        };
        let Some(field) = decompile::fields::comment_field(&result, self.cursor()) else {
            return;
        };
        let mut text = result.code.clone();
        let position = if field.is_empty() {
            text.insert_str(field.start, "// ");
            field.start + 3
        } else {
            field.end
        };
        let previous = self.selection.get_untracked();
        self.selection.set((field, false));
        if !self.accept_edit(&text) {
            self.selection.set(previous);
            return;
        }
        self.show_text(&text, position..position, false);
        if let Some(handle) = self.editor.get_untracked() {
            handle.focus();
        }
    }

    /// Takes the editor's new `text`, into the open draft or as the start of one.
    ///
    /// A new draft starts for the field the selection was in. Returns false when the edit is
    /// refused, and the caller then puts the text back.
    pub(crate) fn accept_edit(self, text: &str) -> bool {
        if self.saving.get_untracked() {
            return false;
        }
        let draft_open = self.edit.with_untracked(Option::is_some);
        if draft_open {
            let accepted = self
                .edit
                .try_update(|edit| {
                    edit.as_mut()
                        .is_some_and(|edit| edit.draft.accept_document(text).is_ok())
                })
                .unwrap_or(false);
            if accepted {
                self.edit_error.set(None);
            }
            return accepted;
        }
        if !self.editable_untracked() || self.source_closed.get_untracked() || self.pinned() {
            return false;
        }
        let Some(result) = self.result.get_untracked() else {
            return false;
        };
        let Some(context) = self.context.get_untracked() else {
            return false;
        };
        let Some(knowledge) = knowledge::document(&context.program.image) else {
            return false;
        };
        let Some(state) = self.open_draft(&result, &context, knowledge, text) else {
            return false;
        };
        self.edit.set(Some(state));
        self.edit_error.set(None);
        true
    }

    /// Resolves what the selection was on and opens a draft for it holding `text`.
    fn open_draft(
        self,
        result: &DecompilerOutput,
        context: &ProgramContext,
        knowledge: Arc<Knowledge>,
        text: &str,
    ) -> Option<EditState> {
        let selected = self.selection.with_untracked(|(range, _)| range.clone());
        let fields = self.fields.get_untracked();
        let within =
            |range: &Range<usize>| range.start <= selected.start && selected.end <= range.end;
        let comment = result.comments.iter().find(|field| {
            within(&decompile::fields::comment_edit_range(
                result,
                field.range.clone(),
            ))
        });
        let local = fields.iter().find(|field| within(&field.range));
        let function = if comment.is_none() && local.is_none() {
            decompile::labels::declaration_name(result)
                .ok()
                .filter(|range| within(range))
        } else {
            None
        };
        let symbol_fields = if comment.is_none() && local.is_none() && function.is_none() {
            decompile::symbols::fields(result, &context.program)
        } else {
            Vec::new()
        };
        let symbol = symbol_fields.iter().find(|field| within(&field.range));
        // `list->next`: the member name, when a user structure declares it.
        let types = knowledge.types(&context.program);
        let members =
            if comment.is_none() && local.is_none() && function.is_none() && symbol.is_none() {
                decompile::members::members(result, &types)
            } else {
                Vec::new()
            };
        let member = members.iter().find(|member| within(&member.range));
        let new_function =
            decompile::fields::starts_function_comment(result, selected.clone(), text);
        let new_local = decompile::fields::starts_local_comment(result, selected.clone(), text);
        // A declaration region takes typing anywhere in it, unless the typing starts a comment.
        let regions = if comment.is_none() {
            decompile::declarations::regions(result)
        } else {
            Vec::new()
        };
        let region = regions
            .into_iter()
            .find(|region| within(&region.range))
            .filter(|_| {
                !new_function
                    && new_local.is_none()
                    && decompile::fields::starts_comment(result, selected.clone(), text).is_none()
            });
        let new_address = if new_function || new_local.is_some() {
            Some(result.function.virtual_address)
        } else if comment.is_none() && local.is_none() {
            decompile::fields::starts_comment(result, selected.clone(), text)
        } else {
            None
        };
        let (range, kind) = if let Some(comment) = comment {
            (
                decompile::fields::comment_edit_range(result, comment.range.clone()),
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
            return None;
        };
        let mut draft = Draft::new(&result.code, range.clone(), kind).ok()?;
        draft.accept_document(text).ok()?;
        let baseline = (*self.baseline.get_untracked()?).clone();
        let source = self.source()?;
        let target = if let Some(comment) = comment {
            let column = decompile::fields::comment_column(&result.code, comment.range.clone());
            let shown =
                decompile::fields::unindent_comment(&result.code[comment.range.clone()], column);
            // Escaped delimiter text remains editable through the program comment editor until
            // a raw-text overlay can preserve its original spelling.
            let local_comment = if let CommentKind::Local { selector } = &comment.kind {
                let records = knowledge.local_comments(&baseline.function).ok()?;
                let record = records.iter().find(|record| &record.selector == selector)?;
                let index = record.resolve(&baseline)?;
                if record.text != shown {
                    return None;
                }
                Some(LocalCommentTarget {
                    variable: baseline.variables[index].clone(),
                    selector: selector.clone(),
                })
            } else {
                let property = if comment.kind == CommentKind::Function {
                    Property::FunctionComment
                } else {
                    Property::Comment
                };
                if knowledge.value(&context.program.location(comment.address), property)
                    != Some(&shown)
                {
                    return None;
                }
                None
            };
            EditTarget::Comment {
                address: comment.address,
                introduced: false,
                delimited: range != comment.range,
                column,
                local: local_comment,
                function: comment.kind == CommentKind::Function,
            }
        } else if let Some(region) = region.clone() {
            EditTarget::Declaration {
                region,
                display: Box::new(result.clone()),
            }
        } else if let Some(field) = new_local {
            let displayed = fields
                .iter()
                .find(|candidate| candidate.variable == field.variable)?;
            let (variable, selector) =
                decompile::fields::original_local(&baseline, result, displayed).ok()?;
            let records = knowledge.local_comments(&baseline.function).ok()?;
            if records.iter().any(|record| record.selector == selector) {
                return None;
            }
            EditTarget::Comment {
                address: variable
                    .addresses
                    .first()
                    .copied()
                    .unwrap_or(baseline.function.virtual_address),
                introduced: true,
                delimited: false,
                column: 0,
                function: false,
                local: Some(LocalCommentTarget { variable, selector }),
            }
        } else if let Some(address) = new_address {
            let property = if new_function {
                Property::FunctionComment
            } else {
                Property::Comment
            };
            if knowledge
                .value(&context.program.location(address), property)
                .is_some()
            {
                return None;
            }
            EditTarget::Comment {
                address,
                introduced: true,
                delimited: false,
                column: 0,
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
            let field = local?;
            let (variable, selector) =
                decompile::fields::original_local(&baseline, result, field).ok()?;
            EditTarget::Local { variable, selector }
        };
        // Other uses of a declaration's variables, or of the edited name.
        let occurrences = if let Some(region) = &region {
            fields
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
                .collect()
        } else if let Some(local) = local.filter(|_| comment.is_none()) {
            fields
                .iter()
                .filter(|field| field.variable == local.variable && field.range != local.range)
                .map(|field| field.range.clone())
                .collect()
        } else if let Some(member) = member {
            members
                .iter()
                .filter(|other| {
                    other.owner == member.owner
                        && other.index == member.index
                        && other.range != member.range
                })
                .map(|other| other.range.clone())
                .collect()
        } else if let Some(symbol) = symbol {
            symbol_fields
                .iter()
                .filter(|other| other.address == symbol.address && other.range != symbol.range)
                .map(|other| other.range.clone())
                .collect()
        } else {
            Vec::new()
        };
        Some(EditState {
            occurrences,
            draft,
            target,
            baseline,
            context: context.clone(),
            knowledge,
            source,
        })
    }

    /// Closes the open draft without saving, putting the code back as it was.
    pub(crate) fn cancel_edit(self) {
        if self.saving.get_untracked() {
            return;
        }
        let Some(edit) = self.edit.try_update(Option::take).flatten() else {
            return;
        };
        let position = edit.draft.range().start;
        self.edit_error.set(None);
        let text = edit.draft.cancel();
        let position = floor_char_boundary(&text, position);
        self.show_text(&text, position..position, false);
    }
}
