//! Editing directly in the decompiled code.
//!
//! Typing on a name, a comment, or a declaration opens a draft for it. Enter saves the draft as a
//! single undo step, and Escape cancels it.

mod caret;
mod commit;

use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

use kirin_app::context::ProgramContext;
use kirin_app::decompile::{self, declarations::Region, draft::Draft, draft::FieldKind};
use kirin_app::knowledge::{Knowledge, Property};
use kirin_app::types::suggest::{self, Suggestion};
use kirin_core::decompiler::{CommentKind, DecompilerOutput, Variable};
use kirin_core::types::TypeId;
use zgui::prelude::*;

use crate::panels::decompiler::model::Decompiler;
use crate::panels::decompiler::refresh::floor_char_boundary;
use crate::project::knowledge;

/// Open draft with the state that saving it needs.
#[derive(Clone)]
pub(crate) struct EditState {
    /// Draft that contains the edited text and its undo history.
    pub draft: Draft,
    /// Other places where the edited name is printed. They follow the draft.
    pub occurrences: Vec<Range<usize>>,
    target: EditTarget,
    baseline: DecompilerOutput,
    context: ProgramContext,
    knowledge: Arc<Knowledge>,
    source: PathBuf,
}

/// Local to which a local comment belongs, identified by its variable and selector.
#[derive(Clone)]
struct LocalCommentTarget {
    variable: Variable,
    selector: String,
}

/// Item that an open draft edits. Saving dispatches on it.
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
        variable: Variable,
        selector: String,
    },
    /// Field of a user structure, written as a member expression.
    Member {
        owner: TypeId,
        index: usize,
        /// Name of the type when the draft began. The title of the draft shows it.
        owner_name: String,
        display: Box<DecompilerOutput>,
    },
    /// Field of a record that the engine recovered. Saving adopts the record with the field
    /// renamed.
    Recovered {
        suggestion: Box<Suggestion>,
        /// Position of the field among the fields of the definition of `suggestion`.
        index: usize,
        display: Box<DecompilerOutput>,
    },
    /// Comment on a statement, on a function, or on a local.
    Comment {
        address: u64,
        /// If true, the comment does not exist yet. The draft starts it.
        introduced: bool,
        /// If true, the comment is rendered as a block comment, so the draft contains only its
        /// body.
        delimited: bool,
        /// Column where the comment opens. Continuation lines are indented to this column. It is
        /// zero for a new comment.
        column: usize,
        local: Option<LocalCommentTarget>,
        /// If true, the comment is the comment of the function.
        function: bool,
    },
}

impl EditState {
    pub(crate) fn is_comment(&self) -> bool {
        matches!(self.target, EditTarget::Comment { .. })
    }

    /// Returns `Some(true)` for a prototype draft, `Some(false)` for a local declaration, and
    /// `None` for other drafts.
    pub(crate) fn declaration(&self) -> Option<bool> {
        match &self.target {
            EditTarget::Declaration { region, .. } => Some(region.prototype),
            _ => None,
        }
    }

    /// Returns the title that the draft bar shows for the edit.
    pub(crate) fn title(&self) -> String {
        let original = self.draft.original_value();
        if self.is_comment() {
            tr!("decompiler-editing-comment")
        } else if let Some(prototype) = self.declaration() {
            if prototype {
                tr!("decompiler-editing-prototype")
            } else {
                tr!("decompiler-editing-declaration", declaration = original)
            }
        } else {
            match &self.target {
                EditTarget::Member { owner_name, .. } => tr!(
                    "decompiler-renaming-field",
                    structure = owner_name.as_str(),
                    field = original
                ),
                EditTarget::Recovered { suggestion, .. } => tr!(
                    "decompiler-adopting-field",
                    engine = suggestion.engine_name.as_str(),
                    structure = suggestion.def.name.as_str(),
                    field = original
                ),
                _ => tr!("decompiler-renaming", name = original),
            }
        }
    }
}

impl Decompiler {
    /// Returns `true` if deleting the selection of the editor would reach outside the open draft,
    /// or if the draft is being saved.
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

    /// Undoes the last change in the editor, or redoes one if `redo` is true.
    ///
    /// While a draft is open, its history is used. Otherwise, the history of the project is used.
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

    /// Opens the comment of the statement at the caret for editing.
    ///
    /// A statement without a comment gets a `// ` marker with the caret after it.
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

    /// Applies the new `text` of the editor to the open draft, or opens a draft for the field under
    /// the selection.
    ///
    /// Returns `false` if the edit is refused. The caller then restores the previous text.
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

    /// Opens a draft with `text` for the item under the selection.
    ///
    /// Returns `None` if nothing editable is under the selection, or if the knowledge no longer
    /// matches the shown output.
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
        // `list->next` is the member name when a user structure declares it.
        let types = knowledge.types(&context.program);
        let members =
            if comment.is_none() && local.is_none() && function.is_none() && symbol.is_none() {
                decompile::members::members(result, &types)
            } else {
                Vec::new()
            };
        let member = members.iter().find(|member| within(&member.range));
        // A field of a record that the engine recovered is renamed by adopting the record. The
        // tuple holds the field, its suggestion, and the other places where the field is printed.
        let recovered = if comment.is_none()
            && local.is_none()
            && function.is_none()
            && symbol.is_none()
            && member.is_none()
        {
            let baseline = self.baseline.get_untracked()?;
            let suggestions = self.suggestions_untracked();
            let all =
                suggest::recovered_members(result, &baseline, &suggestions, context.program.layout);
            all.iter()
                .find(|field| within(&field.range))
                .and_then(|field| {
                    let suggestion = suggestions
                        .iter()
                        .find(|s| s.engine_name == field.engine_name)?
                        .clone();
                    let others = all
                        .iter()
                        .filter(|other| {
                            other.engine_name == field.engine_name
                                && other.index == field.index
                                && other.range != field.range
                        })
                        .map(|other| other.range.clone())
                        .collect::<Vec<_>>();
                    Some((field.clone(), suggestion, others))
                })
        } else {
            None
        };
        let new_function =
            decompile::fields::starts_function_comment(result, selected.clone(), text);
        let new_local = decompile::fields::starts_local_comment(result, selected.clone(), text);
        // Typing anywhere in a declaration region edits it, unless the typing starts a comment.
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
        } else if let Some((field, ..)) = &recovered {
            (field.range.clone(), FieldKind::Name)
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
            // Escaped delimiter text is edited in the program comment editor until a raw-text
            // overlay can keep its original spelling.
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
        } else if let Some((field, suggestion, _)) = &recovered {
            EditTarget::Recovered {
                suggestion: Box::new(suggestion.clone()),
                index: field.index,
                display: Box::new(result.clone()),
            }
        } else {
            let field = local?;
            let (variable, selector) =
                decompile::fields::original_local(&baseline, result, field).ok()?;
            EditTarget::Local { variable, selector }
        };
        // The other uses of the variables of a declaration, or of the edited name, are found here.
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
        } else if let Some((_, _, others)) = recovered {
            others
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

    /// Closes the open draft without saving and puts the code back as it was.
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
