//! Edits made in the decompiler: each saves to the project in one undo
//! step and decompiles again, in the language of the result being edited.
use super::{
    Decompilation, DecompileRequest,
    annotations::{display_types, prepare_annotations},
    apply_local_labels, declarations, fields, function_comment, labels, local_comments,
    local_labels, members,
    selection::unclassified_warning,
    symbols,
};
use kirin_model::{decompiler::DecompilerOutput, program::Program};
use std::path::Path;

pub struct DeclarationEdit<'a> {
    /// The unannotated result the declaration's variables come from.
    pub baseline: &'a DecompilerOutput,
    /// The result the region and its text were taken from.
    pub display: &'a DecompilerOutput,
    pub region: &'a declarations::Region,
    /// The region's edited text.
    pub text: &'a str,
}

pub struct LocalRename<'a> {
    pub baseline: &'a DecompilerOutput,
    pub variable: &'a kirin_model::decompiler::Variable,
    pub selector: &'a str,
    pub name: &'a str,
}

/// A value of a merged variable to split out (see [`DecompileRequest::split_local`]).
pub struct LocalSplit<'a> {
    /// The baseline the panel shows; its function is the one split.
    pub baseline: &'a DecompilerOutput,
    pub split: kirin_model::decompiler::Split,
    /// The instruction of the token split, which the new variable holds.
    pub at: u64,
}

/// How a constant prints, or `None` as the decompiler chooses (see
/// [`DecompileRequest::display_constant`]).
pub struct ConstantDisplayEdit<'a> {
    /// The baseline the panel shows; its function is the one edited.
    pub baseline: &'a DecompilerOutput,
    pub constant: kirin_model::decompiler::Constant,
    pub display: Option<kirin_model::decompiler::DisplayAs>,
}

/// A union field to force where code reads the union, or `None` to let the
/// decompiler choose (see [`DecompileRequest::force_union_field`]).
pub struct UnionFieldEdit<'a> {
    /// The baseline the panel shows; its function is the one edited.
    pub baseline: &'a DecompilerOutput,
    pub edge: &'a kirin_model::decompiler::UnionEdge,
    pub field: Option<usize>,
}

pub struct LocalCommentEdit<'a> {
    pub baseline: &'a DecompilerOutput,
    pub variable: &'a kirin_model::decompiler::Variable,
    pub selector: &'a str,
    pub text: &'a str,
}

pub struct SymbolRename<'a> {
    pub baseline: &'a DecompilerOutput,
    pub address: u64,
    pub name: &'a str,
}

/// A structure member renamed where the decompiler reads it.
pub struct MemberRename<'a> {
    pub baseline: &'a DecompilerOutput,
    /// The result as shown, kept should the engine fail after the save.
    pub display: &'a DecompilerOutput,
    pub owner: kirin_model::types::TypeId,
    pub index: usize,
    pub name: &'a str,
}

pub struct CommentEdit<'a> {
    pub baseline: &'a DecompilerOutput,
    pub address: u64,
    pub text: &'a str,
}

impl DecompileRequest {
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
    /// A function label is a project presentation override, not a type assertion.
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

    pub fn edit_comment(
        &self,
        source: &Path,
        program: &Program,
        knowledge: &crate::knowledge::Knowledge,
        edit: CommentEdit<'_>,
    ) -> Result<(crate::knowledge::Knowledge, Decompilation), String> {
        use kirin_model::decompiler::Annotation;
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
    /// Rename a field of a user structure from a member expression, then
    /// render the function with it. The type changes, so every item and
    /// function using it follows.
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
        let (kirin_model::types::TypeKind::Struct { fields, .. }
        | kirin_model::types::TypeKind::Union { fields, .. }) = &mut def.kind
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
    /// Split a value out of its merged variable, as Ghidra's "Split Out As
    /// New Variable": the value and the values that must stay with it become
    /// a variable of their own. Refused, saving nothing, when the engine
    /// cannot split it there. The function's local names, types and comments
    /// follow their variables into the split result (one undo step).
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
        let directive = edit.split.directive();
        if after.rejected.iter().any(|r| r.directive == directive) {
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
    /// Force a union field where code reads the union, as Ghidra's "Force
    /// Union Field", or let the decompiler choose again. Refused, saving
    /// nothing, when the engine cannot read the union through that field
    /// there.
    pub fn force_union_field(
        &self,
        source: &Path,
        program: &Program,
        knowledge: &crate::knowledge::Knowledge,
        edit: UnionFieldEdit<'_>,
    ) -> Result<(crate::knowledge::Knowledge, Decompilation), String> {
        use kirin_model::decompiler::Annotation;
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
            annotations.push(Annotation::UnionField(forced.clone()));
            let (types, _) = display_types(program, knowledge);
            let display =
                this.run_with_annotations(source, program, function, &types, &annotations)?;
            let directive = forced.directive();
            if display.rejected.iter().any(|r| r.directive == directive) {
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
    /// Print a constant as the user asks (Binary Ninja's "Display As"), or
    /// as the decompiler chooses. Refused, saving nothing, when the engine
    /// cannot print it so, or an enumeration names no member for its value.
    pub fn display_constant(
        &self,
        source: &Path,
        program: &Program,
        knowledge: &crate::knowledge::Knowledge,
        edit: ConstantDisplayEdit<'_>,
    ) -> Result<(crate::knowledge::Knowledge, Decompilation), String> {
        use kirin_model::decompiler::Annotation;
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
            let directive = constant.directive(&display);
            annotations.push(Annotation::DisplayAs { constant, display });
            let (types, _) = display_types(program, knowledge);
            let display =
                this.run_with_annotations(source, program, function, &types, &annotations)?;
            if display.rejected.iter().any(|r| r.directive == directive) {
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
    /// Resolve and render a local label before committing knowledge. Names never
    /// change the engine's variable inventory or naming policy.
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
    /// Save a declaration edited as text (see [`declarations`]): its type,
    /// names, or the function's prototype, as one undoable change, then
    /// render the result with it.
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
        // Saved: render with it. Should the engine fail now, the edit stands
        // and the panel shows the result it already had.
        let output = self
            .run_with_knowledge(source, program, function, Some(&saved))
            .unwrap_or_else(|_| Decompilation {
                baseline: baseline.clone(),
                display: display.clone(),
            });
        Ok((saved, output))
    }
}
