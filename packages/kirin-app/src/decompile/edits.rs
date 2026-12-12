//! Applies edits made in the decompiler.
//!
//! Each edit saves to the project as one undo step, then decompiles again in the language
//! of the result being edited. Every edit method returns the saved knowledge and the
//! decompilation rendered with it.

use super::{
    Decompilation, DecompileRequest,
    annotations::{display_types, prepare_annotations},
    apply_local_labels, declarations, fields, function_comment, labels, local_comments,
    local_labels, members,
    selection::unclassified_warning,
    symbols,
};
use kirin_core::{
    decompiler::{Annotation, DecompilerOutput},
    program::Program,
};
use std::path::Path;

/// Declaration edited as text in the decompiler (see [`declarations`]).
pub struct DeclarationEdit<'a> {
    /// Baseline output of the panel, with debug info but no user knowledge applied.
    pub baseline: &'a DecompilerOutput,

    /// Result shown in the panel. `region` is a span of its code.
    pub display: &'a DecompilerOutput,

    /// Declaration in `display` that `text` replaces.
    pub region: &'a declarations::Region,

    /// Replacement text for `region`, parsed by `declarations::plan`.
    pub text: &'a str,
}

/// Rename of a local variable in the decompiler.
pub struct LocalRename<'a> {
    /// Baseline output of the panel, with debug info but no user knowledge applied.
    pub baseline: &'a DecompilerOutput,

    /// Variable of `baseline` being renamed.
    pub variable: &'a kirin_core::decompiler::Variable,

    /// Name of the local as printed in `baseline`.
    pub selector: &'a str,

    /// New name, or an empty string to remove the saved name.
    pub name: &'a str,
}

/// Value of a merged variable to split out (see [`DecompileRequest::split_local`]).
pub struct LocalSplit<'a> {
    /// Baseline output of the panel, with debug info but no user knowledge applied.
    pub baseline: &'a DecompilerOutput,

    /// Value to split out, as the engine identifies it by address, hash and size.
    pub split: kirin_core::decompiler::Split,

    /// Address of the instruction at the split token. The new variable contains that value.
    pub at: u64,
}

/// Display format for a constant (see [`DecompileRequest::display_constant`]).
pub struct ConstantDisplayEdit<'a> {
    /// Baseline output of the panel, with debug info but no user knowledge applied.
    pub baseline: &'a DecompilerOutput,

    /// Constant whose printed form changes.
    pub constant: kirin_core::decompiler::Constant,

    /// Requested format, or `None` to let the decompiler choose.
    pub display: Option<kirin_core::decompiler::DisplayAs>,
}

/// Union field to force where code reads the union (see [`DecompileRequest::force_union_field`]).
pub struct UnionFieldEdit<'a> {
    /// Baseline output of the panel, with debug info but no user knowledge applied.
    pub baseline: &'a DecompilerOutput,

    /// Place where the code reads the union.
    pub edge: &'a kirin_core::decompiler::UnionEdge,

    /// Index of the field to force, or `None` to let the decompiler choose.
    pub field: Option<usize>,
}

/// Comment on a local variable declaration.
pub struct LocalCommentEdit<'a> {
    /// Baseline output of the panel, with debug info but no user knowledge applied.
    pub baseline: &'a DecompilerOutput,

    /// Variable of `baseline` being commented.
    pub variable: &'a kirin_core::decompiler::Variable,

    /// Name of the local as printed in `baseline`.
    pub selector: &'a str,

    /// New comment, or blank text to remove the comment.
    pub text: &'a str,
}

/// Rename of a symbol referenced in decompiled code.
pub struct SymbolRename<'a> {
    /// Baseline output of the panel, with debug info but no user knowledge applied.
    pub baseline: &'a DecompilerOutput,

    /// Address of the renamed symbol.
    pub address: u64,

    /// New name for the symbol, checked before the save.
    pub name: &'a str,
}

/// Rename of a structure member where the decompiled code reads it.
pub struct MemberRename<'a> {
    /// Baseline output of the panel, with debug info but no user knowledge applied.
    pub baseline: &'a DecompilerOutput,

    /// Result shown in the panel, which is returned if the engine fails after the save.
    pub display: &'a DecompilerOutput,

    /// Structure or union that declares the member.
    pub owner: kirin_core::types::TypeId,

    /// Position of the member among the fields of `owner`.
    pub index: usize,

    /// New name for the member, checked before the type is saved.
    pub name: &'a str,
}

/// Comment at an instruction address mapped in decompiled code.
pub struct CommentEdit<'a> {
    /// Baseline output of the panel, with debug info but no user knowledge applied.
    pub baseline: &'a DecompilerOutput,

    /// Address of the instruction that the comment is attached to.
    pub address: u64,

    /// New comment, or blank text to remove the comment.
    pub text: &'a str,
}

impl DecompileRequest {
    /// Saves a comment on a local variable and renders the function with it.
    ///
    /// # Errors
    ///
    /// Returns an error if:
    ///
    /// - the local changed or cannot be resolved in the result,
    /// - the engine fails, or
    /// - the request is cancelled.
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
            return Err("Local variable changed since this draft was opened".into());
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
            return Err("The local declaration could not be resolved for this comment".into());
        }
        if self.cancellation.is_cancelled() {
            return Err("Comment edit cancelled".into());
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

    /// Renames a symbol referenced by the function and renders the result before saving.
    ///
    /// # Errors
    ///
    /// Returns an error if:
    ///
    /// - the result is stale,
    /// - the name is invalid or collides,
    /// - the engine fails, or
    /// - the request is cancelled.
    ///
    /// Nothing is saved on error.
    pub fn rename_symbol(
        &self,
        source: &Path,
        program: &Program,
        knowledge: &crate::knowledge::Knowledge,
        edit: SymbolRename<'_>,
    ) -> Result<(crate::knowledge::Knowledge, Decompilation), String> {
        if edit.baseline.function.image != program.image
            || edit.baseline.function.address_space != program.address_space
            || edit.baseline.revision != program.revision
        {
            return Err("Symbol reference belongs to a stale or different function".into());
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
            return Err("Rename cancelled".into());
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
    /// Returns an error if:
    ///
    /// - the result is stale,
    /// - the text is invalid,
    /// - the engine fails, or
    /// - the request is cancelled.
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
        if baseline.function.image != program.image
            || baseline.function.address_space != program.address_space
            || baseline.revision != program.revision
            || !program
                .functions
                .iter()
                .any(|function| function.start == baseline.function.virtual_address)
        {
            return Err("Function comment target is not current".into());
        }
        if text.len() > 65536 || text.contains('\0') {
            return Err("Invalid comment text".into());
        }
        let output = self.run_with_knowledge_inner(
            source,
            program,
            baseline.function.virtual_address,
            Some(knowledge),
            Some(text),
        )?;
        if self.cancellation.is_cancelled() {
            return Err("Comment edit cancelled".into());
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
    /// The saved name is a display label. It does not change the function's type.
    ///
    /// # Errors
    ///
    /// Returns an error if:
    ///
    /// - the result is stale,
    /// - the name is invalid or collides,
    /// - the engine fails, or
    /// - the request is cancelled.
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
        if baseline.function.image != program.image
            || baseline.function.address_space != program.address_space
            || baseline.revision != program.revision
            || !program
                .functions
                .iter()
                .any(|function| function.start == baseline.function.virtual_address)
        {
            return Err("Function label target is not current".into());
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
        output.display.warnings.retain(|warning| {
            !warning.starts_with("Saved function label was not applied to the declaration:")
        });
        if self.cancellation.is_cancelled() {
            return Err("Rename cancelled".into());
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
    /// Returns an error if:
    ///
    /// - the address is not mapped in the current result,
    /// - the engine fails, or
    /// - the request is cancelled.
    ///
    /// Nothing is saved on error.
    pub fn edit_comment(
        &self,
        source: &Path,
        program: &Program,
        knowledge: &crate::knowledge::Knowledge,
        edit: CommentEdit<'_>,
    ) -> Result<(crate::knowledge::Knowledge, Decompilation), String> {
        if edit.baseline.function.image != program.image
            || edit.baseline.function.address_space != program.address_space
            || edit.baseline.revision != program.revision
            || !edit
                .baseline
                .mappings
                .iter()
                .any(|m| m.addresses.contains(&edit.address))
        {
            return Err("Comment target is not mapped in the current function".into());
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
            return Err("Comment edit cancelled".into());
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
    /// The type itself changes, so every item and function using it follows. If the engine
    /// fails after the save, the edit stands and the result shown in the panel is returned.
    ///
    /// # Errors
    ///
    /// Returns an error if:
    ///
    /// - the result is stale,
    /// - the name is invalid,
    /// - the type no longer exists or is no longer a structure or union, or
    /// - the request is cancelled before saving.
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
        if baseline.function.image != program.image
            || baseline.function.address_space != program.address_space
            || baseline.revision != program.revision
        {
            return Err("The field belongs to a stale or different function".into());
        }
        let table = knowledge.types(program);
        members::validate_rename(&table, owner, index, name)?;
        let mut def = table
            .get(owner)
            .cloned()
            .ok_or("The type no longer exists")?;
        let (kirin_core::types::TypeKind::Struct { fields, .. }
        | kirin_core::types::TypeKind::Union { fields, .. }) = &mut def.kind
        else {
            return Err("The type is no longer a structure".into());
        };
        let label = format!("Rename field {} to {name}", fields[index].name);
        fields[index].name = name.to_owned();
        if self.cancellation.is_cancelled() {
            return Err("Rename cancelled".into());
        }
        let saved = knowledge.edit_types(
            knowledge.revision(),
            program,
            &label,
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

    /// Splits a value out of its merged variable, like Ghidra's "Split Out As New Variable".
    ///
    /// The value, and the values that must stay with it, become a variable of their own.
    /// Saved local names, types, and comments follow their variables into the split result
    /// in a single undo step.
    ///
    /// # Errors
    ///
    /// Returns an error if:
    ///
    /// - the engine cannot split the variable there,
    /// - the engine fails, or
    /// - the request is cancelled.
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
            return Err("The decompiler cannot split this variable here".into());
        }
        if self.cancellation.is_cancelled() {
            return Err("Split cancelled".into());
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
    /// Returns an error if:
    ///
    /// - the field does not exist,
    /// - the engine cannot read the union through that field there,
    /// - the engine fails, or
    /// - the request is cancelled.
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
            return Err("The union has no such field".into());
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
                return Err("The decompiler cannot read the union through that field here".into());
            }
            if self.cancellation.is_cancelled() {
                return Err("Cancelled".into());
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

    /// Sets how a constant prints, like Binary Ninja's "Display As".
    ///
    /// A `None` format lets the decompiler choose again.
    ///
    /// # Errors
    ///
    /// Returns an error if:
    ///
    /// - the enumeration has no member for the value,
    /// - the engine cannot print the constant that way,
    /// - the engine fails, or
    /// - the request is cancelled.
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
                .ok_or("The enumeration has no member for this value")?;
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
                return Err("The decompiler cannot print this constant that way".into());
            }
            if self.cancellation.is_cancelled() {
                return Err("Cancelled".into());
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

    /// Renames a local variable, rendering the result before saving.
    ///
    /// Kirin applies the name to the printed text itself, so the engine never sees the new name.
    ///
    /// # Errors
    ///
    /// Returns an error if:
    ///
    /// - the name is invalid or already used,
    /// - the engine fails, or
    /// - the request is cancelled.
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
            return Err("This name is already used by another local or argument".into());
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
            return Err("Rename cancelled".into());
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

    /// Saves a declaration edited as text (see [`declarations`]) as a single undo step.
    ///
    /// The edit can change the type of a local, the names of locals, and the function
    /// prototype and name. If the engine fails after the save, the edit stands and the result
    /// shown in the panel is returned.
    ///
    /// # Errors
    ///
    /// Returns an error if:
    ///
    /// - the result is stale,
    /// - the text does not parse,
    /// - a name is invalid or collides, or
    /// - the request is cancelled.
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
        if baseline.function.image != program.image
            || baseline.function.address_space != program.address_space
            || baseline.revision != program.revision
        {
            return Err("The declaration belongs to a stale or different function".into());
        }
        let plan = declarations::plan(
            display,
            region,
            text,
            &knowledge.types(program),
            program.layout,
        )?;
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
        let retype = match &plan.retype {
            Some((field, ty)) => {
                let (variable, selector) = fields::original_local(baseline, display, field)?;
                Some((variable, selector, ty.clone()))
            }
            None => None,
        };
        let parts = crate::knowledge::signatures::DeclarationParts {
            function_name: plan.function_name.as_deref(),
            signature: plan.signature.as_ref(),
            retype: retype
                .as_ref()
                .map(|(variable, selector, ty)| (variable, selector.as_str(), ty)),
            renames: renames
                .iter()
                .map(|(variable, selector, name)| (variable, selector.as_str(), name.as_str()))
                .collect(),
        };
        if self.cancellation.is_cancelled() {
            return Err("Edit cancelled".into());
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
