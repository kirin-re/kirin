//! Edits that the user makes in the decompiler.
//!
//! Each edit is saved to the project as one undo step. The function is then decompiled again in
//! the language of the result being edited. Every edit method returns the saved knowledge with a
//! decompilation rendered from it.

use super::{
    Decompilation, DecompileRequest,
    annotations::{display_types, prepare_annotations},
    apply_local_labels, declarations, fields, function_comment, labels, local_comments,
    local_labels, members,
    selection::unclassified_warning,
    symbols,
};
use crate::knowledge::action::Action;
use kirin_core::{
    decompiler::{Annotation, DecompilerOutput},
    program::Program,
};
use std::path::Path;

//
// MARK: Edit kinds
//

/// Declaration edited as text in the decompiler (see [`declarations`]).
pub struct DeclarationEdit<'a> {
    /// Baseline output of the panel. Debug info is applied to it, but no user knowledge.
    pub baseline: &'a DecompilerOutput,

    /// Result shown in the panel. `region` is a span of its code.
    pub display: &'a DecompilerOutput,

    /// Declaration in `display` that `text` replaces.
    pub region: &'a declarations::Region,

    /// Replacement text for `region`. `declarations::plan` parses it.
    pub text: &'a str,
}

/// Rename of a local variable in the decompiler.
pub struct LocalRename<'a> {
    /// Baseline output of the panel. Debug info is applied to it, but no user knowledge.
    pub baseline: &'a DecompilerOutput,

    /// Variable of `baseline` being renamed.
    pub variable: &'a kirin_core::decompiler::Variable,

    /// Name of the local as printed in `baseline`.
    pub selector: &'a str,

    /// New name. An empty string removes the saved name.
    pub name: &'a str,
}

/// Type change of a local variable in the decompiler or stack frame.
pub struct LocalRetype<'a> {
    /// Baseline output. Debug info is applied to it, but no user knowledge.
    pub baseline: &'a DecompilerOutput,

    /// Variable of `baseline` being retyped.
    pub variable: &'a kirin_core::decompiler::Variable,

    /// Name of the local as printed in `baseline`.
    pub selector: &'a str,

    /// New C type expression. An empty string clears the saved type.
    pub ty: &'a str,
}

/// Value of a merged variable to split out (see [`DecompileRequest::split_local`]).
pub struct LocalSplit<'a> {
    /// Baseline output of the panel. Debug info is applied to it, but no user knowledge.
    pub baseline: &'a DecompilerOutput,

    /// Value to split out. The engine identifies it by address, hash, and size.
    pub split: kirin_core::decompiler::Split,

    /// Address of the instruction at the split token. The new variable contains that value.
    pub at: u64,
}

/// Display format for a constant (see [`DecompileRequest::display_constant`]).
pub struct ConstantDisplayEdit<'a> {
    /// Baseline output of the panel. Debug info is applied to it, but no user knowledge.
    pub baseline: &'a DecompilerOutput,

    /// Constant whose printed form changes.
    pub constant: kirin_core::decompiler::Constant,

    /// Requested format, or `None` to let the decompiler choose.
    pub display: Option<kirin_core::decompiler::DisplayAs>,
}

/// Union field to force where code reads the union (see [`DecompileRequest::force_union_field`]).
pub struct UnionFieldEdit<'a> {
    /// Baseline output of the panel. Debug info is applied to it, but no user knowledge.
    pub baseline: &'a DecompilerOutput,

    /// Place where the code reads the union.
    pub edge: &'a kirin_core::decompiler::UnionEdge,

    /// Index of the field to force, or `None` to let the decompiler choose.
    pub field: Option<usize>,
}

/// Comment on a local variable declaration.
pub struct LocalCommentEdit<'a> {
    /// Baseline output of the panel. Debug info is applied to it, but no user knowledge.
    pub baseline: &'a DecompilerOutput,

    /// Variable of `baseline` being commented.
    pub variable: &'a kirin_core::decompiler::Variable,

    /// Name of the local as printed in `baseline`.
    pub selector: &'a str,

    /// New comment. Blank text removes the comment.
    pub text: &'a str,
}

/// Rename of a symbol referenced in decompiled code.
pub struct SymbolRename<'a> {
    /// Baseline output of the panel. Debug info is applied to it, but no user knowledge.
    pub baseline: &'a DecompilerOutput,

    /// Address of the renamed symbol.
    pub address: u64,

    /// New name for the symbol. It is checked before the save.
    pub name: &'a str,
}

/// Rename of a structure member where the decompiled code reads it.
pub struct MemberRename<'a> {
    /// Baseline output of the panel. Debug info is applied to it, but no user knowledge.
    pub baseline: &'a DecompilerOutput,

    /// Result shown in the panel. It is returned if the engine fails after the save.
    pub display: &'a DecompilerOutput,

    /// Structure or union that declares the member.
    pub owner: kirin_core::types::TypeId,

    /// Position of the member among the fields of `owner`.
    pub index: usize,

    /// New name for the member. It is checked before the type is saved.
    pub name: &'a str,
}

/// Field of a record that the engine recovered, renamed while the record is adopted.
pub struct RecoveredRename<'a> {
    /// Baseline output of the panel. The suggestion was made from it.
    pub baseline: &'a DecompilerOutput,

    /// Result shown in the panel. It is returned if the engine fails after the save.
    pub display: &'a DecompilerOutput,

    /// Record to adopt.
    pub suggestion: &'a crate::types::suggest::Suggestion,

    /// Index of the field in `suggestion`'s type definition.
    pub index: usize,

    /// New name for the field. It is checked before the type is saved.
    pub name: &'a str,
}

/// Comment at an instruction address that is mapped in decompiled code.
pub struct CommentEdit<'a> {
    /// Baseline output of the panel. Debug info is applied to it, but no user knowledge.
    pub baseline: &'a DecompilerOutput,

    /// Address of the instruction the comment is attached to.
    pub address: u64,

    /// New comment. Blank text removes the comment.
    pub text: &'a str,
}

//
// MARK: Saving edits
//

impl DecompileRequest {
    /// Saves a comment on a local variable and renders the function with it.
    ///
    /// # Errors
    ///
    /// Returns an error in these cases:
    ///
    /// - The local changed or cannot be resolved in the result.
    /// - The engine fails.
    /// - The request is cancelled.
    ///
    /// Nothing is saved on error.
    pub fn edit_local_comment(
        &self,
        source: &Path,
        program: &Program,
        knowledge: &crate::knowledge::Knowledge,
        edit: LocalCommentEdit<'_>,
    ) -> Result<(crate::knowledge::Knowledge, Decompilation), String> {
        let this = self.like(edit.baseline);
        let function = edit.baseline.function.virtual_address;
        let splits = knowledge.local_splits(&program.location(function));
        let baseline = this.run_split(source, program, function, &splits)?;
        let original = crate::knowledge::locals::evidence(edit.variable);
        if baseline
            .variables
            .iter()
            .filter(|variable| crate::knowledge::locals::evidence(variable) == original)
            .count()
            != 1
        {
            return Err(tr!("decompile-variable-changed"));
        }
        let (annotations, warnings) = prepare_annotations(program, knowledge, &baseline)?;
        let (types, same_types) = display_types(program, knowledge);
        let mut display = if annotations.is_empty() && same_types {
            baseline.clone()
        } else {
            this.run_with_annotations(
                source,
                program,
                baseline.function.virtual_address,
                &types,
                &annotations,
            )?
        };
        let fields = fields::local_comment_fields(&display)?;
        let declarations = fields::local_fields(&display)?;
        let matches = fields
            .iter()
            .filter(|field| {
                let mut evidence =
                    crate::knowledge::locals::evidence(&display.variables[field.variable]);
                evidence.name = original.name.clone();
                evidence == original
                    && declarations
                        .iter()
                        .find(|declaration| declaration.variable == field.variable)
                        .is_some_and(|declaration| {
                            fields::original_local(&baseline, &display, declaration).is_ok_and(
                                |(resolved, selector)| {
                                    crate::knowledge::locals::evidence(&resolved) == original
                                        && selector == edit.selector
                                },
                            )
                        })
            })
            .count();
        if matches != 1 && !edit.text.trim().is_empty() {
            return Err(tr!("decompile-comment-variable-not-found"));
        }
        if self.cancellation.is_cancelled() {
            return Err(tr!("edit-cancelled"));
        }
        let saved = knowledge.edit_local_comment(
            knowledge.revision(),
            program,
            edit.baseline,
            edit.variable,
            edit.selector,
            edit.text,
        )?;
        display.warnings.extend(warnings);
        display.warnings.extend(unclassified_warning(
            program,
            &saved,
            baseline.function.virtual_address,
            &display.body,
        ));
        labels::apply(&mut display, program, &saved);
        apply_local_labels(&mut display, &baseline, program, &saved);
        local_comments(&mut display, &baseline, &saved);
        function_comment(&mut display, &saved, None);
        Ok((saved, Decompilation { baseline, display }))
    }

    /// Renames a symbol that the function references and renders the result before saving.
    ///
    /// # Errors
    ///
    /// Returns an error in these cases:
    ///
    /// - The result is stale.
    /// - The name is invalid or collides.
    /// - The engine fails.
    /// - The request is cancelled.
    ///
    /// Nothing is saved on error.
    pub fn rename_symbol(
        &self,
        source: &Path,
        program: &Program,
        knowledge: &crate::knowledge::Knowledge,
        edit: SymbolRename<'_>,
    ) -> Result<(crate::knowledge::Knowledge, Decompilation), String> {
        if edit.baseline.function.program != program.id
            || edit.baseline.function.address_space != program.address_space
            || edit.baseline.revision != program.revision
        {
            return Err(tr!("decompiled-function-changed"));
        }
        let mut output = self.run_with_knowledge(
            source,
            program,
            edit.baseline.function.virtual_address,
            Some(knowledge),
        )?;
        symbols::validate(&output.display, program, knowledge, edit.address, edit.name)?;
        symbols::apply(
            &mut output.display,
            program,
            knowledge,
            Some((edit.address, edit.name)),
        );
        if edit.address == output.display.function.virtual_address {
            labels::rename_declaration(&mut output.display, edit.name)?;
        }
        if self.cancellation.is_cancelled() {
            return Err(tr!("edit-cancelled"));
        }
        let saved = knowledge.edit(
            knowledge.revision(),
            program,
            program.location(edit.address),
            crate::knowledge::Property::Name,
            edit.name.into(),
        )?;
        Ok((saved, output))
    }

    /// Saves the comment shown above the function and renders the function with it.
    ///
    /// # Errors
    ///
    /// Returns an error in these cases:
    ///
    /// - The result is stale.
    /// - The text is invalid.
    /// - The engine fails.
    /// - The request is cancelled.
    ///
    /// Nothing is saved on error.
    pub fn edit_function_comment(
        &self,
        source: &Path,
        program: &Program,
        knowledge: &crate::knowledge::Knowledge,
        baseline: &DecompilerOutput,
        text: &str,
    ) -> Result<(crate::knowledge::Knowledge, Decompilation), String> {
        if baseline.function.program != program.id
            || baseline.function.address_space != program.address_space
            || baseline.revision != program.revision
            || !program
                .functions
                .iter()
                .any(|function| function.start == baseline.function.virtual_address)
        {
            return Err(tr!("decompiled-function-changed"));
        }
        if text.len() > 65536 || text.contains('\0') {
            return Err(tr!("comment-invalid"));
        }
        let output = self.run_with_knowledge_inner(
            source,
            program,
            baseline.function.virtual_address,
            Some(knowledge),
            Some(text),
        )?;
        if self.cancellation.is_cancelled() {
            return Err(tr!("edit-cancelled"));
        }
        let saved = knowledge.edit(
            knowledge.revision(),
            program,
            baseline.function.clone(),
            crate::knowledge::Property::FunctionComment,
            text.into(),
        )?;
        Ok((saved, output))
    }

    /// Renames the function and renders the result before saving.
    ///
    /// The saved name is a display label. It does not change the type of the function.
    ///
    /// # Errors
    ///
    /// Returns an error in these cases:
    ///
    /// - The result is stale.
    /// - The name is invalid or collides.
    /// - The engine fails.
    /// - The request is cancelled.
    ///
    /// Nothing is saved on error.
    pub fn rename_function(
        &self,
        source: &Path,
        program: &Program,
        knowledge: &crate::knowledge::Knowledge,
        baseline: &DecompilerOutput,
        name: &str,
    ) -> Result<(crate::knowledge::Knowledge, Decompilation), String> {
        if baseline.function.program != program.id
            || baseline.function.address_space != program.address_space
            || baseline.revision != program.revision
            || !program
                .functions
                .iter()
                .any(|function| function.start == baseline.function.virtual_address)
        {
            return Err(tr!("decompiled-function-changed"));
        }
        let mut output = self.run_with_knowledge(
            source,
            program,
            baseline.function.virtual_address,
            Some(knowledge),
        )?;
        symbols::validate(
            &output.display,
            program,
            knowledge,
            baseline.function.virtual_address,
            name,
        )?;
        labels::rename_declaration(&mut output.display, name)?;
        symbols::apply(
            &mut output.display,
            program,
            knowledge,
            Some((baseline.function.virtual_address, name)),
        );
        output
            .display
            .warnings
            .retain(|warning| !labels::is_name_warning(warning));
        if self.cancellation.is_cancelled() {
            return Err(tr!("edit-cancelled"));
        }
        let saved = knowledge.edit(
            knowledge.revision(),
            program,
            baseline.function.clone(),
            crate::knowledge::Property::Name,
            name.into(),
        )?;
        Ok((saved, output))
    }

    /// Saves a comment at a mapped instruction and renders the function with it.
    ///
    /// # Errors
    ///
    /// Returns an error in these cases:
    ///
    /// - The address is not mapped in the current result.
    /// - The engine fails.
    /// - The request is cancelled.
    ///
    /// Nothing is saved on error.
    pub fn edit_comment(
        &self,
        source: &Path,
        program: &Program,
        knowledge: &crate::knowledge::Knowledge,
        edit: CommentEdit<'_>,
    ) -> Result<(crate::knowledge::Knowledge, Decompilation), String> {
        if edit.baseline.function.program != program.id
            || edit.baseline.function.address_space != program.address_space
            || edit.baseline.revision != program.revision
            || !edit
                .baseline
                .mappings
                .iter()
                .any(|m| m.addresses.contains(&edit.address))
        {
            return Err(tr!("decompiled-function-changed"));
        }
        let (mut annotations, warnings) = prepare_annotations(program, knowledge, edit.baseline)?;
        annotations.retain(|annotation| {
            !matches!(annotation,
            Annotation::Comment { address, .. } if *address == edit.address)
        });
        if !edit.text.trim().is_empty() {
            annotations.push(Annotation::Comment {
                address: edit.address,
                text: edit.text.into(),
            });
        }
        let (types, _) = display_types(program, knowledge);
        let mut display = self.like(edit.baseline).run_with_annotations(
            source,
            program,
            edit.baseline.function.virtual_address,
            &types,
            &annotations,
        )?;
        if self.cancellation.is_cancelled() {
            return Err(tr!("edit-cancelled"));
        }
        let saved = knowledge.edit(
            knowledge.revision(),
            program,
            program.location(edit.address),
            crate::knowledge::Property::Comment,
            edit.text.into(),
        )?;
        display.warnings.extend(warnings);
        display.warnings.extend(unclassified_warning(
            program,
            &saved,
            edit.baseline.function.virtual_address,
            &display.body,
        ));
        labels::apply(&mut display, program, &saved);
        apply_local_labels(&mut display, edit.baseline, program, &saved);
        local_comments(&mut display, edit.baseline, &saved);
        function_comment(&mut display, &saved, None);
        Ok((
            saved,
            Decompilation {
                baseline: edit.baseline.clone(),
                display,
            },
        ))
    }

    /// Renames a field of a user structure or union and saves the type.
    ///
    /// The type itself changes, so every item and function that uses it changes too. If the engine
    /// fails after the save, the edit stands. The result shown in the panel is returned instead.
    ///
    /// # Errors
    ///
    /// Returns an error in these cases:
    ///
    /// - The result is stale.
    /// - The name is invalid.
    /// - The type no longer exists or is no longer a structure or union.
    /// - The request is cancelled before saving.
    ///
    /// Nothing is saved on error.
    pub fn rename_member(
        &self,
        source: &Path,
        program: &Program,
        knowledge: &crate::knowledge::Knowledge,
        edit: MemberRename<'_>,
    ) -> Result<(crate::knowledge::Knowledge, Decompilation), String> {
        let MemberRename {
            baseline,
            display,
            owner,
            index,
            name,
        } = edit;
        if baseline.function.program != program.id
            || baseline.function.address_space != program.address_space
            || baseline.revision != program.revision
        {
            return Err(tr!("decompiled-function-changed"));
        }
        let table = knowledge.types(program);
        members::validate_rename(&table, owner, index, name)?;
        let mut def = table
            .get(owner)
            .cloned()
            .ok_or_else(|| tr!("type-deleted"))?;
        let (kirin_core::types::TypeKind::Struct { fields, .. }
        | kirin_core::types::TypeKind::Union { fields, .. }) = &mut def.kind
        else {
            return Err(tr!("decompile-type-not-structure"));
        };
        let from = std::mem::replace(&mut fields[index].name, name.to_owned());
        if self.cancellation.is_cancelled() {
            return Err(tr!("edit-cancelled"));
        }
        let saved = knowledge.edit_types(
            knowledge.revision(),
            program,
            Action::RenameField {
                from,
                to: name.to_owned(),
            },
            &[crate::knowledge::types::TypeEdit::Set(owner, def)],
        )?;
        let function = baseline.function.virtual_address;
        let output = self
            .run_with_knowledge(source, program, function, Some(&saved))
            .unwrap_or_else(|_| Decompilation {
                baseline: baseline.clone(),
                display: display.clone(),
            });
        Ok((saved, output))
    }

    /// Adopts a record that the engine recovered and renames one of its fields in the same step.
    ///
    /// Creates the type or reuses a matching existing type and applies it to the locals that used
    /// the record. Then decompiles the function again.
    ///
    /// # Errors
    ///
    /// Returns a message in these cases:
    ///
    /// - The program has changed since the baseline was decompiled.
    /// - The name is invalid or another field already has it.
    /// - The adoption fails, for example because the project changed.
    /// - The request is cancelled before saving.
    ///
    /// Nothing is saved on error.
    pub fn adopt_member(
        &self,
        source: &Path,
        program: &Program,
        knowledge: &crate::knowledge::Knowledge,
        edit: RecoveredRename<'_>,
    ) -> Result<(crate::knowledge::Knowledge, Decompilation), String> {
        let RecoveredRename {
            baseline,
            display,
            suggestion,
            index,
            name,
        } = edit;
        if baseline.function.program != program.id
            || baseline.function.address_space != program.address_space
            || baseline.revision != program.revision
        {
            return Err(tr!("decompiled-function-changed"));
        }
        let table = knowledge.types(program);
        let (id, locals) =
            crate::types::suggest::adoption(baseline, suggestion, &table, program.layout);
        let mut def = suggestion.def.clone();
        // The field is checked against a table that already contains the adopted type.
        let mut adopted = (*table).clone();
        adopted.insert(id, def.clone());
        members::validate_rename(&adopted, id, index, name)?;
        let (kirin_core::types::TypeKind::Struct { fields, .. }
        | kirin_core::types::TypeKind::Union { fields, .. }) = &mut def.kind
        else {
            return Err(tr!("decompile-type-not-structure"));
        };
        fields[index].name = name.to_owned();
        if self.cancellation.is_cancelled() {
            return Err(tr!("edit-cancelled"));
        }
        let saved =
            knowledge.adopt_type(knowledge.revision(), program, baseline, id, def, &locals)?;
        let function = baseline.function.virtual_address;
        let output = self
            .run_with_knowledge(source, program, function, Some(&saved))
            .unwrap_or_else(|_| Decompilation {
                baseline: baseline.clone(),
                display: display.clone(),
            });
        Ok((saved, output))
    }

    /// Splits a value out of its merged variable, like Ghidra's "Split Out As New Variable".
    ///
    /// The value becomes a variable of its own, together with any values that must stay with it.
    /// Saved local names, types, and comments move with their variables into the split result in a
    /// single undo step.
    ///
    /// # Errors
    ///
    /// Returns an error in these cases:
    ///
    /// - The engine cannot split the variable there.
    /// - The engine fails.
    /// - The request is cancelled.
    ///
    /// Nothing is saved on error.
    pub fn split_local(
        &self,
        source: &Path,
        program: &Program,
        knowledge: &crate::knowledge::Knowledge,
        edit: LocalSplit<'_>,
    ) -> Result<(crate::knowledge::Knowledge, Decompilation), String> {
        let this = self.like(edit.baseline);
        let function = edit.baseline.function.virtual_address;
        let mut splits = knowledge.local_splits(&edit.baseline.function);
        let before = this.run_split(source, program, function, &splits)?;
        splits.push(edit.split);
        let after = this.run_split(source, program, function, &splits)?;
        if after.declined(&Annotation::Split(edit.split)) {
            return Err(tr!("decompile-split-declined"));
        }
        if self.cancellation.is_cancelled() {
            return Err(tr!("edit-cancelled"));
        }
        let saved = knowledge.split_local(
            knowledge.revision(),
            program,
            &before,
            &after,
            edit.split,
            edit.at,
        )?;
        let output = self.run_with_knowledge(source, program, function, Some(&saved))?;
        Ok((saved, output))
    }

    /// Forces a union field where code reads the union, like Ghidra's "Force Union Field".
    ///
    /// With a `None` field, the decompiler chooses the field again.
    ///
    /// # Errors
    ///
    /// Returns an error in these cases:
    ///
    /// - The field does not exist.
    /// - The engine cannot read the union through that field there.
    /// - The engine fails.
    /// - The request is cancelled.
    ///
    /// Nothing is saved on error.
    pub fn force_union_field(
        &self,
        source: &Path,
        program: &Program,
        knowledge: &crate::knowledge::Knowledge,
        edit: UnionFieldEdit<'_>,
    ) -> Result<(crate::knowledge::Knowledge, Decompilation), String> {
        let this = self.like(edit.baseline);
        let location = &edit.baseline.function;
        let function = location.virtual_address;
        if edit
            .field
            .is_some_and(|field| field >= edit.edge.fields.len())
        {
            return Err(tr!("decompile-union-field-missing"));
        }
        let forced = edit.field.map(|field| edit.edge.force(field));
        if let Some(forced) = &forced {
            let splits = knowledge.local_splits(location);
            let baseline = this.run_split(source, program, function, &splits)?;
            let (mut annotations, _) = prepare_annotations(program, knowledge, &baseline)?;
            annotations
                .retain(|a| !matches!(a, Annotation::UnionField(field) if field.at(edit.edge)));
            let sent = Annotation::UnionField(forced.clone());
            annotations.push(sent.clone());
            let (types, _) = display_types(program, knowledge);
            let display =
                this.run_with_annotations(source, program, function, &types, &annotations)?;
            if display.declined(&sent) {
                return Err(tr!("decompile-union-field-declined"));
            }
            if self.cancellation.is_cancelled() {
                return Err(tr!("edit-cancelled"));
            }
        }
        let saved = knowledge.force_union_field(
            knowledge.revision(),
            program,
            location,
            edit.edge,
            forced,
        )?;
        let output = self.run_with_knowledge(source, program, function, Some(&saved))?;
        Ok((saved, output))
    }

    /// Sets how a constant is printed, like Binary Ninja's "Display As".
    ///
    /// A `None` format lets the decompiler choose again.
    ///
    /// # Errors
    ///
    /// Returns an error in these cases:
    ///
    /// - The enumeration has no member for the value.
    /// - The engine cannot print the constant that way.
    /// - The engine fails.
    /// - The request is cancelled.
    ///
    /// Nothing is saved on error.
    pub fn display_constant(
        &self,
        source: &Path,
        program: &Program,
        knowledge: &crate::knowledge::Knowledge,
        edit: ConstantDisplayEdit<'_>,
    ) -> Result<(crate::knowledge::Knowledge, Decompilation), String> {
        let this = self.like(edit.baseline);
        let location = &edit.baseline.function;
        let function = location.virtual_address;
        let constant = edit.constant;
        if let Some(display_as) = edit.display {
            let display = display_as
                .display(&knowledge.types(program), &constant)
                .ok_or_else(|| tr!("decompile-enumeration-member-missing"))?;
            let splits = knowledge.local_splits(location);
            let baseline = this.run_split(source, program, function, &splits)?;
            let (mut annotations, _) = prepare_annotations(program, knowledge, &baseline)?;
            annotations.retain(
                |a| !matches!(a, Annotation::DisplayAs { constant: c, .. } if *c == constant),
            );
            let sent = Annotation::DisplayAs { constant, display };
            annotations.push(sent.clone());
            let (types, _) = display_types(program, knowledge);
            let display =
                this.run_with_annotations(source, program, function, &types, &annotations)?;
            if display.declined(&sent) {
                return Err(tr!("decompile-display-declined"));
            }
            if self.cancellation.is_cancelled() {
                return Err(tr!("edit-cancelled"));
            }
        }
        let saved = knowledge.display_constant(
            knowledge.revision(),
            program,
            location,
            constant,
            edit.display,
        )?;
        let output = self.run_with_knowledge(source, program, function, Some(&saved))?;
        Ok((saved, output))
    }

    /// Renames a local variable and renders the result before saving.
    ///
    /// Kirin applies the name to the printed text itself, so the engine never sees the new name.
    ///
    /// # Errors
    ///
    /// Returns an error in these cases:
    ///
    /// - The name is invalid or already used.
    /// - The engine fails.
    /// - The request is cancelled.
    ///
    /// Nothing is saved on error.
    pub fn rename_local(
        &self,
        source: &Path,
        program: &Program,
        knowledge: &crate::knowledge::Knowledge,
        rename: LocalRename<'_>,
    ) -> Result<(crate::knowledge::Knowledge, Decompilation), String> {
        let mut output = self.run_with_knowledge(
            source,
            program,
            rename.baseline.function.virtual_address,
            Some(knowledge),
        )?;
        knowledge.validate_local_name(
            &output.baseline,
            rename.variable,
            rename.selector,
            rename.name,
        )?;
        let effective_name = if rename.name.is_empty() {
            rename.selector
        } else {
            rename.name
        };
        let identity = crate::knowledge::locals::evidence(rename.variable);
        if fields::local_fields(&output.display)?.iter().any(|field| {
            output.display.code.get(field.range.clone()) == Some(effective_name)
                && crate::knowledge::locals::evidence(&output.display.variables[field.variable])
                    != identity
        }) {
            return Err(tr!("name-used-by-local"));
        }
        symbols::validate_local_reference_collisions(
            &output.display,
            program,
            knowledge,
            rename.name,
        )?;
        local_labels::apply(
            &mut output.display,
            &output.baseline,
            program,
            knowledge,
            Some((rename.selector, rename.name)),
        )?;
        if self.cancellation.is_cancelled() {
            return Err(tr!("edit-cancelled"));
        }
        let saved = knowledge.edit_local_name(
            knowledge.revision(),
            program,
            rename.baseline,
            rename.variable,
            rename.selector,
            rename.name,
        )?;
        Ok((saved, output))
    }

    /// Saves a new C type expression for a local variable as one undo step and re-decompiles.
    ///
    /// An empty `ty` clears the saved type override.
    ///
    /// # Errors
    ///
    /// Returns an error if the baseline is stale, `ty` fails to parse, or saving fails.
    pub fn retype_local(
        &self,
        source: &Path,
        program: &Program,
        knowledge: &crate::knowledge::Knowledge,
        retype: LocalRetype<'_>,
    ) -> Result<(crate::knowledge::Knowledge, Decompilation), String> {
        let baseline = retype.baseline;
        if baseline.function.program != program.id
            || baseline.function.address_space != program.address_space
            || baseline.revision != program.revision
        {
            return Err(tr!("decompiled-function-changed"));
        }
        let trimmed = retype.ty.trim();
        let parsed = if trimmed.is_empty() {
            None
        } else {
            Some(crate::types::c::parse_type(
                trimmed,
                &knowledge.types(program),
                program.layout,
            )?)
        };
        if self.cancellation.is_cancelled() {
            return Err(tr!("edit-cancelled"));
        }
        let function = baseline.function.virtual_address;
        if let Some(ty) = &parsed {
            self.check_retypes(
                source,
                program,
                knowledge,
                baseline,
                &[(retype.selector, ty)],
            )?;
            if self.cancellation.is_cancelled() {
                return Err(tr!("edit-cancelled"));
            }
        }
        let saved = knowledge.edit_local_type(
            knowledge.revision(),
            program,
            baseline,
            retype.variable,
            retype.selector,
            parsed.as_ref(),
        )?;
        let output = self
            .run_with_knowledge(source, program, function, Some(&saved))
            .unwrap_or_else(|_| Decompilation {
                baseline: baseline.clone(),
                display: baseline.clone(),
            });
        Ok((saved, output))
    }

    /// Runs the engine with proposed local retypes and rejects any the engine declines.
    fn check_retypes(
        &self,
        source: &Path,
        program: &Program,
        knowledge: &crate::knowledge::Knowledge,
        baseline: &DecompilerOutput,
        retypes: &[(&str, &kirin_core::types::TypeExpr)],
    ) -> Result<(), String> {
        if retypes.is_empty() {
            return Ok(());
        }
        let (mut annotations, _) = prepare_annotations(program, knowledge, baseline)?;
        let (types, _) = display_types(program, knowledge);
        let table = knowledge.types(program);
        let mut sent = Vec::with_capacity(retypes.len());
        for (selector, ty) in retypes {
            annotations.retain(|annotation| {
                !matches!(annotation, Annotation::Retype { selector: existing, .. } if existing == selector)
            });
            let annotation = Annotation::Retype {
                selector: (*selector).to_owned(),
                declaration: table.declare(ty, "", kirin_core::types::Spelling::Engine),
                advisory: false,
            };
            annotations.push(annotation.clone());
            sent.push(annotation);
        }
        let function = baseline.function.virtual_address;
        let checked =
            self.run_with_annotations(source, program, function, &types, &annotations)?;
        for annotation in &sent {
            if let Some(reason) = checked.declined_reason(annotation) {
                return Err(reason.to_owned());
            }
        }
        Ok(())
    }

    /// Saves a declaration edited as text (see [`declarations`]) as a single undo step.
    ///
    /// The edit can change a local's type, local names, and the function's name and prototype.
    /// If the engine fails after the save, the edit stands. The result shown in the
    /// panel is returned instead.
    ///
    /// # Errors
    ///
    /// Returns an error in these cases:
    ///
    /// - The result is stale.
    /// - The text does not parse.
    /// - A name is invalid or collides.
    /// - The engine declines a proposed local retype.
    /// - The request is cancelled.
    ///
    /// Nothing is saved on error.
    pub fn edit_declaration(
        &self,
        source: &Path,
        program: &Program,
        knowledge: &crate::knowledge::Knowledge,
        edit: DeclarationEdit<'_>,
    ) -> Result<(crate::knowledge::Knowledge, Decompilation), String> {
        let DeclarationEdit {
            baseline,
            display,
            region,
            text,
        } = edit;
        if baseline.function.program != program.id
            || baseline.function.address_space != program.address_space
            || baseline.revision != program.revision
        {
            return Err(tr!("decompiled-function-changed"));
        }
        let table = knowledge.types(program);
        let plan = match declarations::plan(display, region, text, &table, program.layout) {
            Ok(plan) => plan,
            Err(err) => {
                let unadopted = crate::types::suggest::unadopted_in_text(display, &table, text);
                if region.prototype
                    && unadopted.is_some()
                    && knowledge.signature(&baseline.function).is_none()
                    && let Some(fallback) = declarations::plan_parameter_retypes(
                        display,
                        region,
                        text,
                        &table,
                        program.layout,
                    )?
                {
                    fallback
                } else if let Some(name) = unadopted {
                    return Err(if region.prototype {
                        tr!("decompile-prototype-unadopted-type", name = name)
                    } else {
                        tr!("decompile-declaration-unadopted-type", name = name)
                    });
                } else {
                    return Err(err);
                }
            }
        };
        let function = baseline.function.virtual_address;
        if let Some(name) = &plan.function_name {
            labels::validate_label(name)?;
            symbols::validate(display, program, knowledge, function, name)?;
        }
        let mut renames = Vec::new();

        for (field, name) in &plan.renames {
            let (variable, selector) = fields::original_local(baseline, display, field)?;
            labels::validate_local_label(name)?;
            knowledge.validate_local_name(baseline, &variable, &selector, name)?;
            symbols::validate_local_reference_collisions(display, program, knowledge, name)?;
            renames.push((variable, selector, name.clone()));
        }
        let mut retypes = Vec::new();
        for (field, ty) in &plan.retypes {
            let (variable, selector) = fields::original_local(baseline, display, field)?;
            retypes.push((variable, selector, ty.clone()));
        }
        let proposed: Vec<_> = retypes
            .iter()
            .map(|(_, selector, ty)| (selector.as_str(), ty))
            .collect();
        self.check_retypes(source, program, knowledge, baseline, &proposed)?;
        let parts = crate::knowledge::signatures::DeclarationParts {
            function_name: plan.function_name.as_deref(),
            signature: plan.signature.as_ref(),
            retypes: retypes
                .iter()
                .map(|(variable, selector, ty)| (variable, selector.as_str(), ty))
                .collect(),
            renames: renames
                .iter()
                .map(|(variable, selector, name)| (variable, selector.as_str(), name.as_str()))
                .collect(),
        };
        if self.cancellation.is_cancelled() {
            return Err(tr!("edit-cancelled"));
        }
        let saved = knowledge.edit_declaration(knowledge.revision(), program, baseline, &parts)?;

        // The edit is already saved, so the panel keeps its current result if the engine fails.
        let output = self
            .run_with_knowledge(source, program, function, Some(&saved))
            .unwrap_or_else(|_| Decompilation {
                baseline: baseline.clone(),
                display: display.clone(),
            });
        Ok((saved, output))
    }
}
