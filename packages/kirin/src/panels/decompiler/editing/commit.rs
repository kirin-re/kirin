//! Saving an open draft on a worker as one undo step.
//!
//! When the save finishes, the caret returns to the edited name.

use std::sync::Arc;

use crate::state::App;
use kirin_app::decompile::{
    self, CommentEdit, DeclarationEdit, DecompileRequest, LocalCommentEdit, LocalRename,
    MemberRename, RecoveredRename, SymbolRename,
};
use kirin_core::decompiler::CommentKind;
use zgui::prelude::*;

use super::{EditTarget, caret};
use crate::panels::decompiler::model::Decompiler;
use crate::panels::decompiler::refresh::{floor_char_boundary, publish_signature};
use crate::panels::decompiler::semantic_style;
use crate::project::knowledge;

impl Decompiler {
    /// Saves the open draft (Enter), or closes it if nothing changed.
    pub(crate) fn commit_edit(self) {
        if self.saving.get_untracked() {
            return;
        }
        let Some(edit) = self.edit.get_untracked() else {
            return;
        };
        let (selection, reversed) = self.selection.get_untracked();
        if !edit.draft.changed() {
            self.cancel_edit();
            if !edit.is_comment() {
                self.select_text(selection, reversed, false);
            }
            return;
        }
        if let Err(error) = edit.draft.validate_commit() {
            self.edit_error.set(Some(error));
            return;
        }
        let app = App::get();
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
        // An adopted record takes the existing match's type, or becomes the next new type.
        let member_field = match &target {
            EditTarget::Member { owner, index, .. } => Some((*owner, *index)),
            EditTarget::Recovered {
                suggestion, index, ..
            } => Some((
                suggestion
                    .existing
                    .unwrap_or_else(|| knowledge.types(&program).next_id()),
                *index,
            )),
            _ => None,
        };
        let comment_address = match target {
            EditTarget::Comment { address, .. } => Some(address),
            _ => None,
        };
        let comment_kind = match &target {
            EditTarget::Comment {
                local: Some(local), ..
            } => CommentKind::Local {
                selector: local.selector.clone(),
            },
            EditTarget::Comment { function: true, .. } => CommentKind::Function,
            _ => CommentKind::Statement,
        };
        let name = if matches!(
            target,
            EditTarget::Comment {
                introduced: true,
                ..
            }
        ) {
            decompile::fields::new_comment_text(edit.draft.value()).to_owned()
        } else if let EditTarget::Comment {
            delimited, column, ..
        } = target
        {
            let text = if delimited {
                decompile::fields::block_comment_text(edit.draft.value())
            } else {
                edit.draft.value()
            };
            decompile::fields::unindent_comment(text, column)
        } else {
            edit.draft.value().to_owned()
        };
        let position = edit.draft.range().start;
        let name_selection = (!edit.is_comment())
            .then(|| {
                caret::Selection::capture(
                    edit.draft.value(),
                    edit.draft.range(),
                    selection.clone(),
                    reversed,
                )
            })
            .flatten();
        let image = program.image.clone();
        let request = DecompileRequest::default();
        self.inner
            .update_value(|inner| inner.request = Some(request.clone()));
        self.pending.set(true);
        self.saving.set(true);
        self.edit_error.set(None);
        app.hub.set_activity(
            self.id,
            Some(if declaration {
                tr!("decompiler-saving-declaration")
            } else if comment_address.is_some() {
                tr!("decompiler-saving-comment")
            } else if symbol_address.is_some() {
                tr!("decompiler-saving-symbol-name")
            } else if member_field.is_some() {
                tr!("decompiler-saving-field-name")
            } else if function_name {
                tr!("decompiler-saving-function-name")
            } else {
                tr!("decompiler-saving-local-name")
            }),
        );
        let worker = program.clone();
        let saved = knowledge::edit(&image, move || {
            let program = worker;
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
                EditTarget::Recovered {
                    suggestion,
                    index,
                    display,
                } => request.adopt_member(
                    &source,
                    &program,
                    &knowledge,
                    RecoveredRename {
                        baseline: &baseline,
                        display: &display,
                        suggestion: &suggestion,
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
                let knowledge = Arc::new(knowledge);
                (Arc::clone(&knowledge), (knowledge, output, spans))
            })
        });
        self.spawn(async move {
            let result = saved.await;
            if self.saving.try_get_untracked().is_none() {
                return;
            }
            self.inner.update_value(|inner| inner.request = None);
            self.pending.set(false);
            self.saving.set(false);
            app.hub.set_activity(self.id, None);
            let (knowledge, output, spans) = match result {
                Err(error) => {
                    // A failed save keeps the draft open and shows the error in it.
                    self.edit_error.set(Some(error));
                    return;
                }
                Ok(saved) => saved,
            };
            let local_range = local_identity.as_ref().and_then(|(variable, selector)| {
                decompile::fields::local_fields(&output.display)
                    .ok()?
                    .into_iter()
                    .filter(|field| {
                        decompile::fields::original_local(&output.baseline, &output.display, field)
                            .is_ok_and(|(original, original_selector)| {
                                original == *variable && original_selector == *selector
                            })
                    })
                    .min_by_key(|field| field.range.start.abs_diff(position))
                    .map(|field| field.range)
            });
            let symbol_range = symbol_address.and_then(|address| {
                decompile::symbols::fields(&output.display, &program)
                    .into_iter()
                    .filter(|field| field.address == address)
                    .min_by_key(|field| field.range.start.abs_diff(position))
                    .map(|field| field.range)
            });
            let member_range = member_field.and_then(|(owner, index)| {
                decompile::members::members(&output.display, &knowledge.types(&program))
                    .into_iter()
                    .filter(|member| member.owner == owner && member.index == index)
                    .min_by_key(|member| member.range.start.abs_diff(position))
                    .map(|member| member.range)
            });
            // Record the saved output's revision before closing the draft so that installing the
            // knowledge does not trigger a redundant decompile.
            self.inner
                .update_value(|inner| inner.annotation_revision = Some(knowledge.revision()));
            let fields = decompile::fields::local_fields(&output.display).unwrap_or_default();
            let function_range = function_name
                .then(|| decompile::labels::declaration_name(&output.display).ok())
                .flatten();
            let name_range = function_range
                .or(symbol_range)
                .or(member_range)
                .or(local_range);
            let restored = name_selection.as_ref().and_then(|selection| {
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
                        return floor_char_boundary(&output.display.code, position);
                    }
                    fields
                        .iter()
                        .min_by_key(|f| f.range.start.abs_diff(position))
                        .map_or(0, |f| f.range.start)
                });
            let (selection, reversed) = restored.unwrap_or((position..position, false));
            self.fields.set(Arc::new(fields));
            self.spans.set(Arc::new(spans));
            self.edit.set(None);
            self.show_text(&output.display.code, selection, reversed);
            publish_signature(&output.display);
            self.type_scope
                .update_value(|scope| scope.show(Some(program.clone()), &output.display));
            self.result.set(Some(Arc::new(output.display)));
            self.baseline.set(Some(Arc::new(output.baseline)));
        });
    }
}
