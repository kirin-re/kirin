//! Cancellable decompiler requests; callers should ignore results for superseded selections.
mod calls;
mod comments;
pub mod declarations;
pub mod edit;
pub mod fields;
pub mod labels;
mod local_labels;
pub mod lookup;
pub mod members;
pub mod references;
pub mod symbols;
mod syntax;
use kirin_domain::{decompiler::DecompilerOutput, program::Program};
use std::path::Path;

/// A decompilation's prototype: the text before the body's opening brace,
/// without comments or `__attribute__((…))` groups, on one line. `None` when
/// there is no body.
pub fn signature(code: &str) -> Option<String> {
    let head = &code[..code.find('{')?];
    let mut text = String::new();
    let mut rest = head;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix("/*") {
            rest = after.find("*/").map_or("", |end| &after[end + 2..]);
        } else if let Some(after) = rest.strip_prefix("//") {
            rest = after.find('\n').map_or("", |end| &after[end..]);
        } else {
            let mut chars = rest.chars();
            text.push(chars.next().unwrap());
            rest = chars.as_str();
        }
    }
    // Attributes (noinline, noreturn, …) crowd a one-line heading.
    while let Some(start) = text.find("__attribute__") {
        let mut depth = 0;
        let mut end = text.len();
        for (offset, c) in text[start..].char_indices() {
            match c {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        end = start + offset + 1;
                        break;
                    }
                }
                _ => {}
            }
        }
        text.replace_range(start..end, " ");
    }
    // Rust output opens with `#[allow(…)]` lines, attributes too.
    while let Some(start) = text.find("#[") {
        let mut depth = 0;
        let mut end = text.len();
        for (offset, c) in text[start..].char_indices() {
            match c {
                '[' => depth += 1,
                ']' => {
                    depth -= 1;
                    if depth == 0 {
                        end = start + offset + 1;
                        break;
                    }
                }
                _ => {}
            }
        }
        text.replace_range(start..end, " ");
    }
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    (!line.is_empty()).then_some(line)
}

#[cfg(test)]
mod signature_tests {
    #[test]
    fn signatures_drop_comments_and_join_lines() {
        let code = "/* WARNING: Unknown calling convention */\n// note\n\nundefined8\nmain(int argc,\n     char **argv)\n\n{\n  return 0;\n}\n";
        assert_eq!(
            super::signature(code).as_deref(),
            Some("undefined8 main(int argc, char **argv)")
        );
        assert_eq!(super::signature("/* no body */"), None);
        assert_eq!(
            super::signature(
                "#[allow(non_snake_case, unused_mut)]\nunsafe fn main(mut a: i32) -> i32\n{"
            )
            .as_deref(),
            Some("unsafe fn main(mut a: i32) -> i32")
        );
        assert_eq!(
            super::signature("__attribute__((noinline)) void f(void)\n{").as_deref(),
            Some("void f(void)")
        );
        assert_eq!(super::signature("/* x */ {"), None);
    }
}

pub struct Decompilation {
    /// Immutable result before user assertions, used to reconcile local identity.
    pub baseline: DecompilerOutput,
    pub display: DecompilerOutput,
}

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
    pub variable: &'a kirin_domain::decompiler::Variable,
    pub selector: &'a str,
    pub name: &'a str,
}

/// A value of a merged variable to split out (see [`DecompileRequest::split_local`]).
pub struct LocalSplit<'a> {
    /// The baseline the panel shows; its function is the one split.
    pub baseline: &'a DecompilerOutput,
    pub split: kirin_domain::decompiler::Split,
    /// The instruction of the token split, which the new variable holds.
    pub at: u64,
}

/// How a constant prints, or `None` as the decompiler chooses (see
/// [`DecompileRequest::display_constant`]).
pub struct ConstantDisplayEdit<'a> {
    /// The baseline the panel shows; its function is the one edited.
    pub baseline: &'a DecompilerOutput,
    pub constant: kirin_domain::decompiler::Constant,
    pub display: Option<kirin_domain::decompiler::DisplayAs>,
}

/// A union field to force where code reads the union, or `None` to let the
/// decompiler choose (see [`DecompileRequest::force_union_field`]).
pub struct UnionFieldEdit<'a> {
    /// The baseline the panel shows; its function is the one edited.
    pub baseline: &'a DecompilerOutput,
    pub edge: &'a kirin_domain::decompiler::UnionEdge,
    pub field: Option<usize>,
}

pub struct LocalCommentEdit<'a> {
    pub baseline: &'a DecompilerOutput,
    pub variable: &'a kirin_domain::decompiler::Variable,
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
    pub owner: kirin_domain::types::TypeId,
    pub index: usize,
    pub name: &'a str,
}

pub struct CommentEdit<'a> {
    pub baseline: &'a DecompilerOutput,
    pub address: u64,
    pub text: &'a str,
}

/// What a decompilation reads from a program snapshot besides its source
/// and the user's annotations. The engine analyzes the function itself, so
/// background decoding elsewhere, which raises the program's revision, does
/// not change the output; a result whose inputs are unchanged can be carried
/// to the newer revision with [`rebase`] instead of decompiling again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Inputs {
    image: String,
    address_space: String,
    function: u64,
    /// The instruction set the engine is told, on targets with several.
    isa: Option<String>,
    exclusions: Vec<std::ops::Range<u64>>,
}

pub fn inputs(program: &Program, function: u64) -> Option<Inputs> {
    program
        .functions
        .starting_at(function)
        .is_some()
        .then(|| Inputs {
            image: program.image.clone(),
            address_space: program.address_space.clone(),
            function,
            isa: kirin_kuna::isa::at(program, function),
            exclusions: program.analysis_exclusions.clone(),
        })
}

/// What decides a preview's text, as [`inputs`] does a function's.
pub fn preview_inputs(program: &Program, run: &std::ops::Range<u64>) -> Inputs {
    Inputs {
        image: program.image.clone(),
        address_space: program.address_space.clone(),
        function: run.start,
        isa: kirin_kuna::isa::at(program, run.start),
        exclusions: program.analysis_exclusions.clone(),
    }
}

/// The code a read-only preview decompiles at `address`, outside every
/// function: the run of decoded instructions holding it, when the run
/// starts where code is known to begin (a seed, or a label: the first label
/// of an object's code section is decoded from at load). A label reached
/// only partway through other code starts no run, so it is not previewed:
/// the engine would print a fragment as a function.
pub fn preview(
    program: &Program,
    knowledge: Option<&crate::knowledge::Knowledge>,
    address: u64,
) -> Option<std::ops::Range<u64>> {
    /// Runs longer than this are not walked to find their start.
    const LIMIT: usize = 65_536;
    if program.function_at(address).is_some() {
        return None;
    }
    let instructions = &program.instructions;
    let mut index = instructions
        .partition_point(|i| i.address <= address)
        .checked_sub(1)?;
    let end_of =
        |i: &kirin_domain::program::Instruction| i.address.saturating_add(i.bytes.len() as u64);
    if address >= end_of(&instructions[index]) {
        return None;
    }
    let contiguous = |before: &kirin_domain::program::Instruction,
                      after: &kirin_domain::program::Instruction| {
        end_of(before) == after.address && program.function_at(after.address).is_none()
    };
    let mut steps = 0;
    while index > 0
        && contiguous(&instructions[index - 1], &instructions[index])
        && program
            .function_at(instructions[index - 1].address)
            .is_none()
    {
        index -= 1;
        steps += 1;
        if steps > LIMIT {
            return None;
        }
    }
    let start = instructions[index].address;
    if !program.seeds.contains_key(&start)
        && crate::symbols::label(program, knowledge, start).is_none()
    {
        return None;
    }
    let mut last = index;
    while last + 1 < instructions.len()
        && contiguous(&instructions[last], &instructions[last + 1])
        && last - index < LIMIT
    {
        last += 1;
    }
    Some(start..end_of(&instructions[last]))
}

/// Carries a result to `revision` of a program with the same [`inputs`].
pub fn rebase(result: &mut DecompilerOutput, revision: u64) {
    result.revision = revision;
}

#[derive(Clone, Default)]
pub struct DecompileRequest {
    cancellation: kirin_kuna::Cancellation,
    /// Output language override (`None` lets Kuna pick based on the binary).
    language: Option<kirin_domain::decompiler::OutputLanguage>,
}
impl DecompileRequest {
    /// The same request (sharing its cancellation) in `language`.
    pub fn in_language(&self, language: Option<kirin_domain::decompiler::OutputLanguage>) -> Self {
        Self {
            cancellation: self.cancellation.clone(),
            language,
        }
    }
    /// The same request in the language `result` was printed in, so an edit
    /// re-runs in the language the user is reading.
    pub fn like(&self, result: &DecompilerOutput) -> Self {
        self.in_language(kirin_domain::decompiler::OutputLanguage::parse(
            &result.language,
        ))
    }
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
        use kirin_domain::decompiler::Annotation;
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
        let (kirin_domain::types::TypeKind::Struct { fields, .. }
        | kirin_domain::types::TypeKind::Union { fields, .. }) = &mut def.kind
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
        use kirin_domain::decompiler::Annotation;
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
        use kirin_domain::decompiler::Annotation;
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
    pub fn cancel(&self) {
        self.cancellation.cancel();
    }
    pub fn run(
        &self,
        source: &Path,
        program: &Program,
        function: u64,
    ) -> Result<DecompilerOutput, String> {
        self.run_split(source, program, function, &[])
    }
    /// The baseline with `splits`: what the engine makes of the function with
    /// the debug info and the variables the user split out. Local records
    /// resolve against it, so a split-off variable is a local like any other.
    pub fn run_split(
        &self,
        source: &Path,
        program: &Program,
        function: u64,
        splits: &[kirin_domain::decompiler::Split],
    ) -> Result<DecompilerOutput, String> {
        // What the engine makes of the function with the debug info alone.
        let (mut annotations, notes) = debug_baseline(program, function);
        annotations.extend(
            splits
                .iter()
                .map(|split| kirin_domain::decompiler::Annotation::Split(*split)),
        );
        let types = if program.debug.from_kirin() {
            engine_types(program, &program.debug.types)
        } else {
            Default::default()
        };
        let mut result =
            self.run_with_annotations(source, program, function, &types, &annotations)?;
        result.warnings.extend(notes);
        Ok(result)
    }
    /// Decompiles with `types` installed in the engine's program (every type
    /// its decompiles may use: they are loaded once, see `kirin_kuna::server`)
    /// and the function's `annotations`.
    pub fn run_with_annotations(
        &self,
        source: &Path,
        program: &Program,
        function: u64,
        types: &kirin_domain::types::EngineTypes,
        annotations: &[kirin_domain::decompiler::Annotation],
    ) -> Result<DecompilerOutput, String> {
        let mut result = kirin_kuna::Kuna::discover()
            .decompile_in(
                source,
                program,
                function,
                types,
                annotations,
                self.language,
                &self.cancellation,
            )
            .map_err(|e| explain_engine_error(&e.to_string(), program, function))?;
        // Declined type knowledge leaves a correct but less specific result.
        let declined: Vec<_> = result
            .rejected
            .iter()
            .map(|r| {
                format!(
                    "The decompiler did not apply “{}”: {}",
                    r.directive,
                    r.detail.lines().next().unwrap_or_default()
                )
            })
            .collect();
        result.warnings.extend(declined);
        let names = || {
            program
                .functions
                .iter()
                .map(|function| function.name.as_str())
        };
        result.identifiers.locals = fields::local_fields_with_names(&result, names()).ok();
        result.identifiers.declaration = syntax::parse(&result, names())
            .ok()
            .and_then(|tree| syntax::declaration(&result, &tree).ok());
        result.identifiers.bindings = Some(calls::resolve(&result, program, |_| None).bindings);
        result.identifiers.references = Some(references::resolve(&result, program, None));
        Ok(result)
    }

    /// Decompiles the code `run` (see [`preview`]) as if a function began
    /// there, for reading only: the program is unchanged and nothing is
    /// saved, but the user's names and comments show as they would.
    pub fn run_preview(
        &self,
        source: &Path,
        program: &Program,
        run: std::ops::Range<u64>,
        knowledge: Option<&crate::knowledge::Knowledge>,
    ) -> Result<Decompilation, String> {
        let mut program = program.clone();
        let index = program.functions.partition_point(|f| f.start < run.start);
        let function = kirin_domain::program::Function {
            name: crate::symbols::label(&program, knowledge, run.start)
                .map_or_else(|| format!("sub_{:x}", run.start), str::to_owned),
            start: run.start,
            end: run.end,
            blocks: vec![],
            isa: program.seeds.get(&run.start).cloned().flatten(),
            noreturn: false,
            name_source: Default::default(),
        };
        program.functions.insert(index, function);
        self.run_with_knowledge(source, &program, run.start, knowledge)
    }

    pub fn run_with_knowledge(
        &self,
        source: &Path,
        program: &Program,
        function: u64,
        knowledge: Option<&crate::knowledge::Knowledge>,
    ) -> Result<Decompilation, String> {
        self.run_with_knowledge_inner(source, program, function, knowledge, None)
    }

    fn run_with_knowledge_inner(
        &self,
        source: &Path,
        program: &Program,
        function: u64,
        knowledge: Option<&crate::knowledge::Knowledge>,
        comment: Option<&str>,
    ) -> Result<Decompilation, String> {
        let language = knowledge
            .and_then(|knowledge| knowledge.decompiler_language(&program.location(function)));
        let this = self.in_language(language);
        let splits = knowledge
            .map(|knowledge| knowledge.local_splits(&program.location(function)))
            .unwrap_or_default();
        let baseline = this.run_split(source, program, function, &splits)?;
        let Some(knowledge) = knowledge else {
            return Ok(Decompilation {
                display: baseline.clone(),
                baseline,
            });
        };
        let (annotations, mut warnings) = prepare_annotations(program, knowledge, &baseline)?;
        let (types, same_types) = display_types(program, knowledge);
        let mut display = if annotations.is_empty() && same_types {
            baseline.clone()
        } else {
            match this.run_with_annotations(source, program, function, &types, &annotations) {
                Ok(display) => display,
                Err(error) => {
                    if self.cancellation.is_cancelled() {
                        return Err(error);
                    }
                    warnings.push(format!(
                        "Saved annotations were not applied by the decompiler: {error}"
                    ));
                    baseline.clone()
                }
            }
        };
        display.warnings.extend(warnings);
        display.warnings.extend(unclassified_warning(
            program,
            knowledge,
            function,
            &display.body,
        ));
        labels::apply(&mut display, program, knowledge);
        apply_local_labels(&mut display, &baseline, program, knowledge);
        local_comments(&mut display, &baseline, knowledge);
        function_comment(&mut display, knowledge, comment);
        Ok(Decompilation { baseline, display })
    }
}

/// Stops the resident decompilers of closed programs, freeing the memory
/// their loaded programs hold.
pub fn release(images: &[String]) {
    kirin_kuna::server::stop_images(images);
}

/// Whether `address` is in bytes the user marked unclassified.
pub fn manually_unclassified(
    program: &Program,
    knowledge: &crate::knowledge::Knowledge,
    address: u64,
) -> bool {
    knowledge.classifications(program).is_ok_and(|ranges| {
        ranges.iter().any(|entry| {
            entry.classification == crate::knowledge::Classification::Undefined
                && entry.range.contains(&address)
        })
    })
}

/// The decompiler reads a function's bytes itself, so it decodes bytes the
/// user marked unclassified inside it. Say which, rather than hide them.
fn unclassified_warning(
    program: &Program,
    knowledge: &crate::knowledge::Knowledge,
    function: u64,
    body: &[std::ops::Range<u64>],
) -> Option<String> {
    let ranges = knowledge.classifications(program).ok()?;
    let extent = program
        .functions
        .binary_search_by_key(&function, |f| f.start)
        .ok()
        .map(|index| function..program.functions[index].end);
    let covered: Vec<std::ops::Range<u64>> =
        extent.into_iter().chain(body.iter().cloned()).collect();
    let mut found: Vec<std::ops::Range<u64>> = ranges
        .iter()
        .filter(|entry| entry.classification == crate::knowledge::Classification::Undefined)
        .filter_map(|entry| {
            covered
                .iter()
                .filter(|range| range.start < entry.range.end && entry.range.start < range.end)
                .map(|range| entry.range.start.max(range.start)..entry.range.end.min(range.end))
                .reduce(|a, b| a.start.min(b.start)..a.end.max(b.end))
        })
        .collect();
    found.sort_by_key(|range| range.start);
    let first = found.first()?;
    let bytes: u64 = found.iter().map(|range| range.end - range.start).sum();
    let more = match found.len() {
        1 => String::new(),
        count => format!(" and {} more ranges", count - 1),
    };
    Some(format!(
        "Includes {bytes} bytes marked unclassified, at 0x{:x}..0x{:x}{more}; the decompiler reads them as code",
        first.start, first.end
    ))
}

fn apply_local_labels(
    result: &mut DecompilerOutput,
    baseline: &DecompilerOutput,
    program: &Program,
    knowledge: &crate::knowledge::Knowledge,
) {
    if let Err(error) = local_labels::apply(result, baseline, program, knowledge, None) {
        result
            .warnings
            .push(format!("Saved local labels were not applied: {error}"));
    }
}

fn local_comments(
    result: &mut DecompilerOutput,
    baseline: &DecompilerOutput,
    knowledge: &crate::knowledge::Knowledge,
) {
    if let Err(error) = comments::apply_locals(result, baseline, knowledge) {
        result
            .warnings
            .push(format!("Saved local comments were not applied: {error}"));
    }
}

fn function_comment(
    result: &mut DecompilerOutput,
    knowledge: &crate::knowledge::Knowledge,
    proposed: Option<&str>,
) {
    if let Some(text) = proposed.or_else(|| {
        knowledge.value(
            &result.function,
            crate::knowledge::Property::FunctionComment,
        )
    }) {
        comments::prepend_function(result, text);
    }
}

fn prepare_annotations(
    program: &Program,
    knowledge: &crate::knowledge::Knowledge,
    baseline: &DecompilerOutput,
) -> Result<(Vec<kirin_domain::decompiler::Annotation>, Vec<String>), String> {
    use crate::knowledge::Property;
    use kirin_domain::decompiler::Annotation;
    let resolved = knowledge.resolve_local_names(baseline)?;
    let mut annotations = Vec::new();
    let mut warnings: Vec<_> = resolved.unresolved.iter().map(|name| {
        format!("Saved local name ‘{}’ needs reconciliation; its original variable no longer matches uniquely.", name.name)
    }).collect();
    let mapped: std::collections::BTreeSet<_> = baseline
        .mappings
        .iter()
        .flat_map(|mapping| mapping.addresses.iter().copied())
        .collect();
    for (location, property, value) in knowledge.annotations(program) {
        if property != Property::Comment
            || !(baseline.contains_address(location.virtual_address)
                || (baseline.body.is_empty()
                    && program
                        .function_at(location.virtual_address)
                        .is_some_and(|f| f.start == baseline.function.virtual_address)))
        {
            continue;
        }
        if mapped.contains(&location.virtual_address) {
            annotations.push(Annotation::Comment {
                address: location.virtual_address,
                text: value.into(),
            });
        } else {
            warnings.push(format!("Comment at 0x{:x} is retained in the project but has no mapped decompiler statement.", location.virtual_address));
        }
    }
    let (types, notes) = type_annotations(program, knowledge, baseline);
    annotations.extend(types);
    warnings.extend(notes);
    annotations.extend(
        knowledge
            .local_splits(&baseline.function)
            .into_iter()
            .map(Annotation::Split),
    );
    annotations.extend(
        knowledge
            .union_fields(&baseline.function)
            .into_iter()
            .map(Annotation::UnionField),
    );
    let displays = knowledge.constant_displays(&baseline.function);
    if !displays.is_empty() {
        let types = knowledge.types(program);
        for (constant, display) in displays {
            match display.display(&types, &constant) {
                Some(display) => annotations.push(Annotation::DisplayAs { constant, display }),
                None => warnings.push(format!(
                    "The constant 0x{:x} at 0x{:x} is shown as a number: its enumeration no longer names it.",
                    constant.value, constant.address
                )),
            }
        }
    }
    Ok((annotations, warnings))
}

/// Declarations and `data` types for the typed globals the function uses,
/// the user's signature and local types, and (for C debug info, which Kirin
/// hands the decompiler) the debug info's knowledge under them. Records are
/// declared in the engine's subset; the notes say which layouts it can only
/// approximate.
fn type_annotations(
    program: &Program,
    knowledge: &crate::knowledge::Knowledge,
    baseline: &DecompilerOutput,
) -> (Vec<kirin_domain::decompiler::Annotation>, Vec<String>) {
    use kirin_domain::{
        data::DataType,
        decompiler::{Annotation, identifiers::Target},
        types::Spelling,
    };
    // The project's table, not the program's: a type edit reaches the
    // project before the recomposed program does.
    let table = knowledge.types(program);
    let types = &table;
    // The function's signature and its locals' types, as saved.
    let signature = knowledge.signature(&baseline.function);
    let (locals, unresolved) = knowledge.resolve_local_types(baseline);
    let mut notes: Vec<String> = unresolved
        .iter()
        .map(|record| {
            format!(
                "Saved type of local ‘{}’ needs reconciliation; its original variable no longer matches uniquely.",
                record.selector
            )
        })
        .collect();
    let mut annotations = Vec::new();
    let mut roots = Vec::new();
    // Directives name a local as the output prints it (`a0`), which can
    // differ from the inventory's spelling (`param_1`).
    let printed = if locals.is_empty() {
        Vec::new()
    } else {
        fields::local_fields(baseline).unwrap_or_default()
    };
    for record in &locals {
        let Some(index) = baseline
            .variables
            .iter()
            .position(|v| crate::knowledge::locals::evidence(v) == record.evidence)
        else {
            continue;
        };
        // A saved signature types (and may rename) its parameters.
        if let (Some(signature), Some(argument)) = (&signature, baseline.variables[index].arg_index)
            && (argument as usize) < signature.params.len()
        {
            continue;
        }
        let Some(selector) = printed
            .iter()
            .find(|field| field.variable == index)
            .map(|field| field.selector.clone())
        else {
            notes.push(format!(
                "Saved type of local ‘{}’ was not applied; the variable is not printed.",
                record.selector
            ));
            continue;
        };
        roots.extend(crate::knowledge::signatures::named_types(&record.ty));
        annotations.push(Annotation::Retype {
            selector,
            declaration: types.declare(&record.ty, "", Spelling::Engine),
            advisory: false,
        });
    }
    // The debug info's types for stack locals nothing else types.
    if program.debug.from_kirin()
        && let Some(debug) = program.debug.locals.get(&baseline.function.virtual_address)
    {
        let printed = fields::local_fields(baseline).unwrap_or_default();
        for (index, variable) in baseline.variables.iter().enumerate() {
            let Some(local) = debug_local(debug, baseline, variable) else {
                continue;
            };
            // A saved local type takes precedence.
            if locals
                .iter()
                .any(|r| crate::knowledge::locals::evidence(variable) == r.evidence)
            {
                continue;
            }
            let Some(selector) = printed
                .iter()
                .find(|field| field.variable == index)
                .map(|field| field.selector.clone())
            else {
                continue;
            };
            // The engine changes a scalar local's width only to grow a
            // record or array over it, and reads no array of pointers.
            let resolved = types.resolve(&local.ty);
            let aggregate = match resolved {
                kirin_domain::types::TypeExpr::Array(element, count) => {
                    *count > 0
                        && !matches!(
                            types.resolve(element),
                            kirin_domain::types::TypeExpr::Pointer(_)
                        )
                }
                kirin_domain::types::TypeExpr::Named(id) => matches!(
                    types.get(*id).map(|d| &d.kind),
                    Some(
                        kirin_domain::types::TypeKind::Struct { .. }
                            | kirin_domain::types::TypeKind::Union { .. }
                    )
                ),
                _ => false,
            };
            if !aggregate && types.size_of(&local.ty, program.layout).ok() != Some(variable.size) {
                continue;
            }
            if matches!(resolved, kirin_domain::types::TypeExpr::Array(..)) && !aggregate {
                continue;
            }
            let declaration = types.declare(&local.ty, "", Spelling::Engine);
            // Already so: a retype would only meet the engine's storage checks.
            if variable.ty.as_deref() == Some(declaration.as_str()) {
                continue;
            }
            roots.extend(crate::knowledge::signatures::named_types(&local.ty));
            annotations.push(Annotation::Retype {
                selector,
                declaration,
                advisory: true,
            });
        }
    }
    let own_signature = signature.is_some();
    if let Some(signature) = signature {
        let ty = kirin_domain::types::TypeExpr::Function(Box::new(signature));
        roots.extend(crate::knowledge::signatures::named_types(&ty));
        let name = if kirin_domain::types::identifier(&baseline.name) {
            baseline.name.clone()
        } else {
            format!("fun_{:x}", baseline.function.virtual_address)
        };
        annotations.push(Annotation::Prototype {
            declaration: types.declare(&ty, &name, Spelling::Engine),
        });
    }
    let typed: std::collections::BTreeMap<u64, (kirin_domain::types::TypeId, u32)> = program
        .data
        .iter()
        .filter_map(|data| match data.kind {
            DataType::Typed { id, count } => Some((data.address, (id, count))),
            _ => None,
        })
        .collect();
    let function = baseline.function.virtual_address;
    let mut used = referenced(program, function);
    if let Some(references) = &baseline.identifiers.references {
        used.extend(references.iter().filter_map(|r| match r.target {
            Target::Address(address) => Some(address),
            _ => None,
        }));
    }
    used.extend(baseline.tokens.iter().filter_map(|token| token.global));
    let globals: Vec<_> = used
        .iter()
        .filter_map(|address| typed.get(address).map(|t| (*address, *t)))
        .collect();
    roots.extend(globals.iter().map(|(_, (id, _))| *id));
    // The saved signatures of the functions it calls, so the engine types
    // what it passes them and what they return, as Ghidra propagates a
    // callee's prototype into its callers. Locals with a saved type keep
    // it: their own directives win.
    let mut callees: std::collections::BTreeSet<u64> = baseline
        .tokens
        .iter()
        .filter_map(|token| token.callee)
        .collect();
    callees.extend(used.iter().copied());
    let mut prototyped = std::collections::BTreeSet::new();
    for address in callees {
        if address == function || program.functions.starting_at(address).is_none() {
            continue;
        }
        let Some(signature) = knowledge.signature(&program.location(address)) else {
            continue;
        };
        let ty = kirin_domain::types::TypeExpr::Function(Box::new(signature));
        let named = crate::knowledge::signatures::named_types(&ty);
        // A signature naming a type since deleted would make the engine
        // refuse every annotation of this function, not only this one.
        if !types
            .closure(&named)
            .iter()
            .chain(&named)
            .all(|id| types.get(*id).is_some())
        {
            notes.push(format!(
                "The saved signature of {} names a type that no longer exists; calls to it are decompiled without it.",
                callee_name(program, knowledge, address)
            ));
            continue;
        }
        roots.extend(named);
        let name = callee_name(program, knowledge, address);
        annotations.push(Annotation::PrototypeAt {
            address,
            declaration: types.declare(&ty, &name, Spelling::Engine),
        });
        prototyped.insert(address);
    }
    // Call signatures: the prototype one call is read with. The name in the
    // declaration is not the engine's concern.
    for (address, signature) in knowledge.call_signatures(&program.location(function)) {
        let ty = kirin_domain::types::TypeExpr::Function(Box::new(signature));
        let named = crate::knowledge::signatures::named_types(&ty);
        if !types
            .closure(&named)
            .iter()
            .chain(&named)
            .all(|id| types.get(*id).is_some())
        {
            notes.push(format!(
                "The call signature at 0x{address:x} names a type that no longer exists; the call is decompiled without it."
            ));
            continue;
        }
        roots.extend(named);
        annotations.push(Annotation::CallSignature {
            address,
            declaration: types.declare(&ty, "call", Spelling::Engine),
        });
    }
    // What the debug info says beneath it: the user's signatures and typed
    // globals take precedence.
    let debug = if program.debug.from_kirin() {
        debug_directives(
            program,
            types,
            function,
            &used,
            |address| {
                (address == function && own_signature)
                    || prototyped.contains(&address)
                    || typed.contains_key(&address)
            },
            |address| {
                crate::symbols::user_name(program, Some(knowledge), address)
                    .filter(|name| kirin_domain::types::identifier(name))
                    .map(str::to_owned)
            },
        )
    } else {
        // The engine reads the debug info itself and holds its types.
        roots.retain(|id| program.debug.types.get(*id).is_none());
        (Vec::new(), Vec::new())
    };
    roots.extend(debug.1);
    // Byte strings it refers to, so the engine reads them as text rather
    // than as numbers. Debug info's types take precedence.
    let strings: Vec<_> = used
        .iter()
        .filter(|address| !program.debug.globals.contains_key(address))
        .filter_map(|address| {
            let index = program
                .data
                .binary_search_by_key(address, |data| data.address)
                .ok()?;
            let data = &program.data[index];
            let DataType::String(encoding) = data.kind else {
                return None;
            };
            // Only byte strings: the engine prints wide text only as its
            // `wchar_t`, whose width its compiler spec decides (often 2 bytes
            // where the program's is 4) and Kirin cannot know, while an
            // integer array would stop it printing the literal it finds
            // itself.
            if !matches!(
                encoding,
                kirin_domain::data::Encoding::Ascii | kirin_domain::data::Encoding::Utf8
            ) {
                return None;
            }
            let element = kirin_domain::types::TypeExpr::Char;
            let count = u32::try_from(data.bytes.len()).ok()?;
            (count > 0).then(|| {
                (
                    *address,
                    kirin_domain::types::TypeExpr::Array(Box::new(element), count),
                )
            })
        })
        .collect();
    if annotations.is_empty() && roots.is_empty() && debug.0.is_empty() && strings.is_empty() {
        return (Vec::new(), notes);
    }
    // The engine holds every type (`engine_types`); these are the ones this
    // function's directives name, whose approximations are worth a note.
    let (_, approximated) =
        types.kuna_types_beside(&roots, program.layout, &engine_has(program, types));
    let mut annotations: Vec<_> = annotations.into_iter().chain(debug.0).collect();
    for (address, (id, count)) in globals {
        let name = crate::symbols::name(program, Some(knowledge), address)
            .filter(|name| kirin_domain::types::identifier(name))
            .map_or_else(|| format!("dat_{address:x}"), str::to_owned);
        let ty = kirin_domain::types::TypeExpr::Named(id);
        let ty = if count > 1 {
            kirin_domain::types::TypeExpr::Array(Box::new(ty), count)
        } else {
            ty
        };
        annotations.push(Annotation::GlobalType {
            address,
            // The engine reads `data` declarations without a semicolon.
            declaration: types.declare(&ty, &name, Spelling::Engine),
        });
    }
    for (address, ty) in strings {
        let name = crate::symbols::name(program, Some(knowledge), address)
            .filter(|name| kirin_domain::types::identifier(name))
            .map_or_else(|| format!("str_{address:x}"), str::to_owned);
        annotations.push(Annotation::GlobalType {
            address,
            declaration: types.declare(&ty, &name, Spelling::Engine),
        });
    }
    notes.extend(approximated.into_iter().map(|(id, reason)| {
        format!(
            "{} is approximated for the decompiler: {reason}",
            types.get(id).map_or("A type", |d| d.name.as_str())
        )
    }));
    (annotations, notes)
}

/// The name a callee's prototype directive declares: its name when that is
/// a C identifier, else one made from its address.
fn callee_name(program: &Program, knowledge: &crate::knowledge::Knowledge, address: u64) -> String {
    crate::symbols::name(program, Some(knowledge), address)
        .filter(|name| kirin_domain::types::identifier(name))
        .map_or_else(|| format!("fun_{address:x}"), str::to_owned)
}

/// The debug info's knowledge for decompiling `function` without knowledge
/// of the user's: declarations, then its own and its callees' signatures and
/// the types of the globals it uses. Empty unless Kirin hands the
/// decompiler this program's debug info (C).
fn debug_baseline(
    program: &Program,
    function: u64,
) -> (Vec<kirin_domain::decompiler::Annotation>, Vec<String>) {
    if !program.debug.from_kirin() {
        return (Vec::new(), Vec::new());
    }
    let table = &program.debug.types;
    let used = referenced(program, function);
    let (directives, roots) =
        debug_directives(program, table, function, &used, |_| false, |_| None);
    let (_, approximated) =
        table.kuna_types_beside(&roots, program.layout, &engine_has(program, table));
    let notes = approximated
        .into_iter()
        .map(|(id, reason)| {
            format!(
                "{} is approximated for the decompiler: {reason}",
                table.get(id).map_or("A type", |d| d.name.as_str())
            )
        })
        .collect();
    (directives, notes)
}

/// Every type the engine is given for `program`'s decompiles with `table`:
/// all of it for C debug info (Kirin's own), else only the user's types,
/// since the engine reads other languages' debug info itself.
pub fn engine_types(
    program: &Program,
    table: &kirin_domain::types::TypeTable,
) -> kirin_domain::types::EngineTypes {
    use kirin_domain::types::{EngineTypes, TypeTable};
    use std::sync::Mutex;
    // Every decompile asks for these, for a table that rarely changes; the
    // comparison costs far less than writing out every record.
    type Entry = (String, bool, TypeTable, EngineTypes);
    static CACHE: Mutex<Vec<Entry>> = Mutex::new(Vec::new());
    let own = program.debug.from_kirin() && program.debug.files.is_empty();
    if let Some((.., types)) = CACHE
        .lock()
        .unwrap()
        .iter()
        .find(|(image, from, cached, _)| *image == program.image && *from == own && cached == table)
    {
        return types.clone();
    }
    let ids: Vec<_> = table
        .iter()
        .map(|(id, _)| id)
        .filter(|id| program.debug.from_kirin() || program.debug.types.get(*id).is_none())
        .collect();
    let types = table
        .kuna_types_beside(&ids, program.layout, &engine_has(program, table))
        .0;
    let mut cache = CACHE.lock().unwrap();
    if cache.len() >= 4 {
        cache.remove(0);
    }
    cache.push((program.image.clone(), own, table.clone(), types.clone()));
    types
}

/// The types for decompiling with `knowledge`, and whether they are the
/// baseline's (so a function without annotations reads the same).
fn display_types(
    program: &Program,
    knowledge: &crate::knowledge::Knowledge,
) -> (kirin_domain::types::EngineTypes, bool) {
    let types = engine_types(program, &knowledge.types(program));
    let same = if program.debug.from_kirin() {
        engine_types(program, &program.debug.types) == types
    } else {
        types == Default::default()
    };
    (types, same)
}

/// The debug info's stack local that `variable` is: a non-parameter that is
/// alone at its stack offset among the engine's locals and the debug info's.
fn debug_local<'a>(
    locals: &'a [kirin_domain::types::DebugLocal],
    output: &DecompilerOutput,
    variable: &kirin_domain::decompiler::Variable,
) -> Option<&'a kirin_domain::types::DebugLocal> {
    let offset = variable.stack_offset?;
    if variable.arg_index.is_some()
        || output
            .variables
            .iter()
            .filter(|other| other.stack_offset == Some(offset))
            .count()
            != 1
    {
        return None;
    }
    let mut found = locals.iter().filter(|local| local.offset == offset);
    match (found.next(), found.next()) {
        (Some(local), None) => Some(local),
        _ => None,
    }
}

/// Whether the engine holds a record exactly as `table` has it: an unedited
/// record of the program's own DWARF (it interns those layouts even with its
/// pass off), which it then keeps where Kirin could only approximate it. It
/// reads no PDB, so it holds none of a PDB's.
fn engine_has<'a>(
    program: &'a Program,
    table: &'a kirin_domain::types::TypeTable,
) -> impl Fn(kirin_domain::types::TypeId) -> bool + 'a {
    move |id| {
        program.debug.from_kirin()
            && program.debug.files.is_empty()
            && program
                .debug
                .types
                .get(id)
                .is_some_and(|derived| table.get(id) == Some(derived))
    }
}

/// Addresses `function`'s code refers to: call and jump targets and memory
/// operands.
fn referenced(program: &Program, function: u64) -> std::collections::BTreeSet<u64> {
    let mut used = std::collections::BTreeSet::new();
    let Some(found) = program.functions.starting_at(function) else {
        return used;
    };
    let ranges: Vec<std::ops::Range<u64>> = if found.blocks.is_empty() {
        std::iter::once(found.start..found.end).collect()
    } else {
        found.blocks.iter().map(|b| b.start..b.end).collect()
    };
    for range in ranges {
        let first = program
            .instructions
            .partition_point(|i| i.address < range.start);
        for instruction in program.instructions[first..]
            .iter()
            .take_while(|i| i.address < range.end)
        {
            used.extend(instruction.target);
            used.extend(instruction.memory_references.iter().map(|r| r.address));
        }
    }
    used
}

/// Signatures and global types from the debug info for decompiling
/// `function` with `table`'s types, and the types they name. `taken` says
/// which addresses the user typed already. A signature or global naming a
/// type `table` no longer holds (one the user deleted) is left out.
fn debug_directives(
    program: &Program,
    table: &kirin_domain::types::TypeTable,
    function: u64,
    used: &std::collections::BTreeSet<u64>,
    taken: impl Fn(u64) -> bool,
    label: impl Fn(u64) -> Option<String>,
) -> (
    Vec<kirin_domain::decompiler::Annotation>,
    Vec<kirin_domain::types::TypeId>,
) {
    use kirin_domain::{
        decompiler::Annotation,
        types::{Spelling, TypeExpr},
    };
    let debug = &program.debug;
    let mut annotations = Vec::new();
    let mut roots = Vec::new();
    let complete = |ty: &TypeExpr| {
        let named = crate::knowledge::signatures::named_types(ty);
        table
            .closure(&named)
            .iter()
            .all(|id| table.get(*id).is_some())
            && named.iter().all(|id| table.get(*id).is_some())
    };
    // The function and every function it calls or jumps to.
    let mut functions: Vec<u64> = vec![function];
    functions.extend(
        used.iter()
            .copied()
            .filter(|address| *address != function && debug.functions.contains_key(address)),
    );
    for address in functions {
        let Some(signature) = debug.functions.get(&address) else {
            continue;
        };
        if taken(address) {
            continue;
        }
        let Some(name) = program
            .function_at(address)
            .filter(|f| f.start == address)
            .map(|f| f.name.as_str())
            .filter(|name| kirin_domain::types::identifier(name))
        else {
            continue;
        };
        let ty = TypeExpr::Function(Box::new(signature.clone()));
        if !complete(&ty) {
            continue;
        }
        roots.extend(crate::knowledge::signatures::named_types(&ty));
        let declaration = table.declare(&ty, name, Spelling::Engine);
        annotations.push(if address == function {
            Annotation::Prototype { declaration }
        } else {
            Annotation::PrototypeAt {
                address,
                declaration,
            }
        });
    }
    // Globals the code names: directly, at a field inside one, or through a
    // pointer to one held in data it reads (a literal pool).
    let layout = program.layout;
    let containing = |address: u64| {
        let (&start, (_, ty)) = debug.globals.range(..=address).next_back()?;
        let size = table.size_of(ty, layout).unwrap_or(1).max(1);
        (address < start.saturating_add(size)).then_some(start)
    };
    let mut globals = std::collections::BTreeSet::new();
    for &address in used {
        globals.extend(containing(address));
        // A block of merged globals (clang's `.L_MergedGlobals`) is named
        // at its start and read at offsets into it.
        let index = program
            .evidence
            .symbols
            .partition_point(|s| s.address < address);
        if let Some(block) = program.evidence.symbols[index..]
            .iter()
            .take_while(|s| s.address == address)
            .map(|s| s.size)
            .max()
            .filter(|size| *size > 0)
        {
            globals.extend(
                debug
                    .globals
                    .range(address..address.saturating_add(block))
                    .map(|(start, _)| *start),
            );
        }
        let index = program.data.partition_point(|d| d.address < address);
        if let Some(data) = program.data.get(index).filter(|d| d.address == address)
            && data.kind
                == kirin_domain::data::DataType::Scalar(kirin_domain::data::Scalar::Pointer)
            && data.bytes.len() == layout.pointer_bytes as usize
            && data.bytes.len() <= 8
        {
            let mut word = [0u8; 8];
            let value = if layout.big_endian {
                word[8 - data.bytes.len()..].copy_from_slice(&data.bytes);
                u64::from_be_bytes(word)
            } else {
                word[..data.bytes.len()].copy_from_slice(&data.bytes);
                u64::from_le_bytes(word)
            };
            globals.extend(containing(value));
        }
    }
    for address in globals {
        if taken(address) {
            continue;
        }
        let (name, ty) = &debug.globals[&address];
        // The engine reads no zero-length array (an extern `t[]` whose
        // storage is elsewhere).
        if !complete(ty) || matches!(table.resolve(ty), TypeExpr::Array(_, 0)) {
            continue;
        }
        roots.extend(crate::knowledge::signatures::named_types(ty));
        // A saved label renames it: the debug info's name is beneath.
        let name = label(address).unwrap_or_else(|| name.clone());
        annotations.push(Annotation::GlobalType {
            address,
            declaration: table.declare(ty, &name, Spelling::Engine),
        });
    }
    (annotations, roots)
}

/// Convert line mappings to one address selection, including the final instruction's bytes.
/// Sparse mappings retain separate ranges; unrelated intervening code is excluded.
pub fn selection_for_text(
    result: &DecompilerOutput,
    program: &Program,
    text: std::ops::Range<usize>,
) -> Option<kirin_domain::Selection> {
    use kirin_domain::Selection;
    if result.function.image != program.image
        || result.function.address_space != program.address_space
        || result.revision != program.revision
    {
        return None;
    }
    let addresses = result.addresses_for_selection(text.clone());
    let first = *addresses.first()?;
    if text.is_empty() {
        return program
            .regions
            .iter()
            .any(|r| r.contains(first))
            .then(|| Selection::Object(program.location(first)));
    }
    let mut ranges = Vec::new();
    for address in addresses {
        let index = program
            .instructions
            .partition_point(|instruction| instruction.address <= address);
        let instruction = program.instructions.get(index.checked_sub(1)?)?;
        let end = instruction
            .address
            .checked_add(instruction.bytes.len() as u64)?;
        if address >= end || !program.contains_range(&(instruction.address..end)) {
            return None;
        }
        ranges.push(instruction.address..end);
    }
    Selection::from_ranges(program.location(first), ranges)
}

/// Keep a decompilation's identity while navigating its detached body chunks.
/// Explicit selection of another entry still opens that function. A selection
/// published by the decompiler itself must not feed back into a different owner.
/// Kuna's failure in words a user can act on, with its own last line kept
/// for reference. Following a function's flow out of mapped memory usually
/// means the function does not start at code, or is decoded in the wrong
/// instruction set.
fn explain_engine_error(error: &str, program: &Program, function: u64) -> String {
    let detail = error
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or(error)
        .trim()
        .trim_start_matches("error: ");
    let Some(address) = error.split("Unable to load ").nth(1).and_then(|rest| {
        let hex = rest.split(" at r0x").nth(1)?;
        let end = hex
            .find(|c: char| !c.is_ascii_hexdigit())
            .unwrap_or(hex.len());
        u64::from_str_radix(&hex[..end], 16).ok()
    }) else {
        return error.to_owned();
    };
    let mode = match program
        .functions
        .starting_at(function)
        .and_then(|f| f.isa.as_deref())
    {
        Some("thumb") => " (decoded as Thumb)",
        Some("arm") => " (decoded as ARM)",
        _ => "",
    };
    format!(
        "The code at 0x{function:x}{mode} leads to 0x{address:x}, outside mapped memory, so it \
         probably is not a function. Check that it starts at code and uses the right \
         instruction set, or delete the function.\n\nDecompiler: {detail}"
    )
}

pub fn function_for_address(
    program: &Program,
    address: u64,
    preferred: Option<&DecompilerOutput>,
    from_preferred: bool,
) -> Option<u64> {
    let ordinary = program.function_at(address).map(|function| function.start);
    if let Some(result) = preferred
        && result.function.image == program.image
        && result.function.address_space == program.address_space
        && result.contains_address(address)
        && program
            .functions
            .iter()
            .any(|function| function.start == result.function.virtual_address)
        && (from_preferred || (result.revision == program.revision && ordinary != Some(address)))
    {
        return Some(result.function.virtual_address);
    }
    ordinary
}

#[cfg(test)]
mod engine_error_tests {
    use super::*;
    use kirin_domain::program::sample;
    #[test]
    fn previews_code_outside_functions_from_where_it_starts() {
        let mut program = sample();
        // The first function's code, with no function: a run of contiguous
        // instructions.
        let main = program.functions.remove(0);
        let run: Vec<_> = program
            .instructions
            .iter()
            .filter(|i| main.start <= i.address && i.address < main.end)
            .map(|i| (i.address, i.bytes.len() as u64))
            .collect();
        let end = run.last().map(|(a, n)| a + n).unwrap();
        let inner = run[2].0;
        // Nothing says where it begins: no preview.
        assert_eq!(preview(&program, None, inner), None);
        // A label at its start does; a label inside it does not.
        program.labels.insert(inner, "loop".into());
        assert_eq!(preview(&program, None, inner), None);
        program.labels.insert(main.start, "code".into());
        assert_eq!(preview(&program, None, inner), Some(main.start..end));
        // So does a seed.
        program.labels.remove(&main.start);
        program.seeds.insert(main.start, None);
        assert_eq!(preview(&program, None, main.start), Some(main.start..end));
        // Inside a function, or off code, there is nothing to preview.
        assert_eq!(preview(&sample(), None, main.start), None);
        assert_eq!(preview(&program, None, 0x2000), None);
    }
    #[test]
    fn running_out_of_memory_is_explained() {
        let program = sample();
        let error = "Kuna exited with exit status: 1: note: 0x38061b2 is interior\nerror: decompilation failed for sub_38061b2 in /x.elf: Unable to load 512 bytes at r0x038098ee";
        let explained = explain_engine_error(error, &program, 0x38061b2);
        assert!(
            explained.starts_with("The code at 0x38061b2 leads to 0x38098ee"),
            "{explained}"
        );
        assert!(explained.ends_with("Unable to load 512 bytes at r0x038098ee"));
        assert_eq!(
            explain_engine_error("other failure", &program, 0x1000),
            "other failure"
        );
    }
}

#[cfg(test)]
mod selection_tests {
    use super::selection_for_text;
    #[test]
    fn detached_keyd_body_keeps_its_owner_without_capturing_intervening_functions() {
        let captured: serde_json::Value = serde_json::from_str(include_str!(
            "../tests/fixtures/identifiers/keyd-keyboard.json"
        ))
        .unwrap();
        let function = &captured["functions"][0];
        let mut program = sample();
        let template = program.functions[0].clone();
        program.functions = [
            (0x400fd7, 0x40103b, "create_virtual_keyboard.cold"),
            (0x405000, 0x405020, "other"),
            (0x410e50, 0x411000, "create_virtual_keyboard"),
        ]
        .into_iter()
        .map(|(start, end, name)| {
            let mut f = template.clone();
            f.start = start;
            f.end = end;
            f.name = name.into();
            f
        })
        .collect();
        let mut output = DecompilerOutput {
            tokens: Vec::new(),
            rejected: Vec::new(),
            types: Vec::new(),
            function: program.location(0x410e50),
            revision: program.revision,
            name: "create_virtual_keyboard".into(),
            language: "c".into(),
            code: function["code"].as_str().unwrap().into(),
            body: function["ranges"]
                .as_array()
                .unwrap()
                .iter()
                .map(|range| range["start"].as_u64().unwrap()..range["end"].as_u64().unwrap())
                .collect(),
            mappings: function["line_mappings"]
                .as_array()
                .unwrap()
                .iter()
                .map(|mapping| LineMapping {
                    line: mapping["line_number"].as_u64().unwrap() as usize,
                    addresses: serde_json::from_value(mapping["addresses"].clone()).unwrap(),
                })
                .collect(),
            variables: vec![],
            comments: vec![],
            warnings: vec![],
            identifiers: Default::default(),
        };
        let line = output.line_range(11).unwrap();
        assert_eq!(
            output.addresses_for_selection(line.start..line.start),
            vec![0x401018]
        );
        assert_eq!(program.function_at(0x401018).unwrap().start, 0x400fd7);
        for own in [false, true] {
            assert_eq!(
                super::function_for_address(&program, 0x401018, Some(&output), own),
                Some(0x410e50)
            );
            assert_eq!(
                super::function_for_address(&program, 0x405001, Some(&output), own),
                Some(0x405000)
            );
        }
        assert_eq!(
            super::function_for_address(&program, 0x400fd7, Some(&output), false),
            Some(0x400fd7)
        );
        assert_eq!(
            super::function_for_address(&program, 0x400fd7, Some(&output), true),
            Some(0x410e50)
        );
        // Background decoding changes revision, not the decompiler's navigation intent.
        program.revision += 1;
        assert_eq!(
            super::function_for_address(&program, 0x401018, Some(&output), true),
            Some(0x410e50)
        );
        output.function.image = "another-image".into();
        assert_eq!(
            super::function_for_address(&program, 0x401018, Some(&output), true),
            Some(0x400fd7)
        );
    }

    #[test]
    fn unclassified_bytes_inside_a_function_are_reported() {
        use crate::decompile::{manually_unclassified, unclassified_warning};
        use crate::knowledge::{Classification, Knowledge};
        let program = sample();
        let path = std::env::temp_dir().join(format!(
            "kirin-unclassified-{}-{}.kirin",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let knowledge = Knowledge::load_at(&program, None, path.clone()).unwrap();
        let function = program.functions[0].clone();
        assert_eq!(
            unclassified_warning(&program, &knowledge, function.start, &[]),
            None
        );
        let inside = function.start + 1..function.start + 3;
        let knowledge = knowledge
            .classify(
                knowledge.revision(),
                &program,
                inside.clone(),
                Some(Classification::Undefined),
            )
            .unwrap();
        assert!(manually_unclassified(&program, &knowledge, inside.start));
        assert!(!manually_unclassified(&program, &knowledge, function.start));
        let warning = unclassified_warning(&program, &knowledge, function.start, &[]).unwrap();
        assert!(
            warning.contains(&format!(
                "2 bytes marked unclassified, at 0x{:x}..0x{:x}",
                inside.start, inside.end
            )),
            "{warning}"
        );
        // A range outside the function and its body is not reported.
        let other = program.functions[1].start;
        assert_eq!(unclassified_warning(&program, &knowledge, other, &[]), None);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn comments_apply_only_to_mapped_statements_in_the_selected_function() {
        use crate::knowledge::{Knowledge, Property};
        use kirin_domain::decompiler::Annotation;
        let program = sample();
        let path = std::env::temp_dir().join(format!(
            "kirin-comment-plan-{}-{}.kirin",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut knowledge = Knowledge::load_at(&program, None, path.clone()).unwrap();
        for (address, text) in [
            (0x1001, "mapped"),
            (0x1002, "unmapped"),
            (0x1040, "other function"),
        ] {
            knowledge = knowledge
                .edit(
                    knowledge.revision(),
                    &program,
                    program.location(address),
                    Property::Comment,
                    text.into(),
                )
                .unwrap();
        }
        let baseline = DecompilerOutput {
            tokens: Vec::new(),
            rejected: Vec::new(),
            types: Vec::new(),
            body: Vec::new(),
            identifiers: Default::default(),
            function: program.location(0x1000),
            revision: program.revision,
            name: "main".into(),
            language: "c".into(),
            code: "call();".into(),
            variables: vec![],
            warnings: vec![],
            comments: vec![],
            mappings: vec![LineMapping {
                line: 1,
                addresses: vec![0x1001],
            }],
        };
        let (annotations, warnings) =
            super::prepare_annotations(&program, &knowledge, &baseline).unwrap();
        assert_eq!(
            annotations,
            vec![Annotation::Comment {
                address: 0x1001,
                text: "mapped".into()
            }]
        );
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("0x1002"));
        assert_eq!(
            knowledge.value(&program.location(0x1002), Property::Comment),
            Some("unmapped")
        );
        let mut split = baseline.clone();
        split.body = vec![0x1000..0x1010, 0x1040..0x1041];
        split.mappings[0].addresses.push(0x1040);
        let (annotations, _) = super::prepare_annotations(&program, &knowledge, &split).unwrap();
        assert!(annotations.contains(&Annotation::Comment {
            address: 0x1040,
            text: "other function".into(),
        }));
        let _ = std::fs::remove_file(path);
    }
    use kirin_domain::{
        Selection,
        decompiler::{DecompilerOutput, LineMapping},
        program::sample,
    };
    #[test]
    fn mapped_text_spans_include_complete_instructions_and_reject_stale_sources() {
        let program = sample();
        let mut code = DecompilerOutput {
            tokens: Vec::new(),
            rejected: Vec::new(),
            types: Vec::new(),
            body: Vec::new(),
            identifiers: Default::default(),
            function: program.location(0x1000),
            revision: program.revision,
            name: "main".into(),
            language: "c".into(),
            code: "first();\n// no mapping\nsecond();\n".into(),
            warnings: vec![],
            comments: vec![],
            variables: vec![],
            mappings: vec![
                LineMapping {
                    line: 1,
                    addresses: vec![0x1001],
                },
                LineMapping {
                    line: 3,
                    addresses: vec![0x1009, 0x100a],
                },
            ],
        };
        assert_eq!(
            selection_for_text(&code, &program, 0..code.code.len()),
            Some(Selection::Ranges {
                start: program.location(0x1001),
                ranges: vec![0x1001..0x1004, 0x1009..0x100e]
            })
        );
        assert_eq!(
            selection_for_text(&code, &program, 0..0),
            Some(Selection::Object(program.location(0x1001)))
        );
        assert!(selection_for_text(&code, &program, 9..12).is_none());
        code.revision += 1;
        assert!(selection_for_text(&code, &program, 0..8).is_none());
        code.revision = program.revision;
        code.function.image = "other".into();
        assert!(selection_for_text(&code, &program, 0..8).is_none());
    }
}

#[cfg(test)]
mod input_tests {
    use super::inputs;
    #[test]
    fn unrelated_analysis_keeps_inputs_but_backing_changes_do_not() {
        let mut program = kirin_domain::program::sample();
        let before = inputs(&program, 0x1000).expect("known function");
        // Background decoding elsewhere: a new revision and a new function.
        program.revision += 1;
        program.functions[1].end += 4;
        assert_eq!(inputs(&program, 0x1000), Some(before.clone()));
        program.analysis_exclusions.push(0x1000..0x1004);
        assert_ne!(inputs(&program, 0x1000), Some(before));
        assert_eq!(inputs(&program, 0x1001), None);
    }
}
