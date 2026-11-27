//! Cancellable worker operation. A caller must reject results for superseded selections.
mod calls;
mod comments;
pub mod edit;
pub mod fields;
pub mod labels;
mod local_labels;
pub mod references;
pub mod symbols;
mod syntax;
use kirin_domain::{program::Program, pseudocode::Pseudocode};
use std::path::Path;

pub struct Decompilation {
    /// Immutable result before user assertions, used to reconcile local identity.
    pub baseline: Pseudocode,
    pub display: Pseudocode,
}

pub struct LocalRename<'a> {
    pub baseline: &'a Pseudocode,
    pub variable: &'a kirin_domain::pseudocode::Variable,
    pub selector: &'a str,
    pub name: &'a str,
}

pub struct LocalCommentEdit<'a> {
    pub baseline: &'a Pseudocode,
    pub variable: &'a kirin_domain::pseudocode::Variable,
    pub selector: &'a str,
    pub text: &'a str,
}

pub struct SymbolRename<'a> {
    pub baseline: &'a Pseudocode,
    pub address: u64,
    pub name: &'a str,
}

pub struct CommentEdit<'a> {
    pub baseline: &'a Pseudocode,
    pub address: u64,
    pub text: &'a str,
}

#[derive(Clone, Default)]
pub struct DecompileRequest {
    cancellation: kirin_kuna::Cancellation,
}
impl DecompileRequest {
    pub fn edit_local_comment(
        &self,
        source: &Path,
        program: &Program,
        knowledge: &crate::knowledge::Knowledge,
        edit: LocalCommentEdit<'_>,
    ) -> Result<(crate::knowledge::Knowledge, Decompilation), String> {
        let baseline = self.run(source, program, edit.baseline.function.virtual_address)?;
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
        let mut display = if annotations.is_empty() {
            baseline.clone()
        } else {
            self.run_with_annotations(
                source,
                program,
                baseline.function.virtual_address,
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
        baseline: &Pseudocode,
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
        baseline: &Pseudocode,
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
        use kirin_domain::pseudocode::Annotation;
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
        let mut display = self.run_with_annotations(
            source,
            program,
            edit.baseline.function.virtual_address,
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
    pub fn cancel(&self) {
        self.cancellation.cancel();
    }
    pub fn run(
        &self,
        source: &Path,
        program: &Program,
        function: u64,
    ) -> Result<Pseudocode, String> {
        self.run_with_annotations(source, program, function, &[])
    }
    pub fn run_with_annotations(
        &self,
        source: &Path,
        program: &Program,
        function: u64,
        annotations: &[kirin_domain::pseudocode::Annotation],
    ) -> Result<Pseudocode, String> {
        let mut result = kirin_kuna::Kuna::discover()
            .decompile_with_annotations(source, program, function, annotations, &self.cancellation)
            .map_err(|e| e.to_string())?;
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
        let baseline = self.run(source, program, function)?;
        let Some(knowledge) = knowledge else {
            return Ok(Decompilation {
                display: baseline.clone(),
                baseline,
            });
        };
        let (annotations, mut warnings) = prepare_annotations(program, knowledge, &baseline)?;
        let mut display = if annotations.is_empty() {
            baseline.clone()
        } else {
            match self.run_with_annotations(source, program, function, &annotations) {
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
        labels::apply(&mut display, program, knowledge);
        apply_local_labels(&mut display, &baseline, program, knowledge);
        local_comments(&mut display, &baseline, knowledge);
        function_comment(&mut display, knowledge, comment);
        Ok(Decompilation { baseline, display })
    }
}

fn apply_local_labels(
    result: &mut Pseudocode,
    baseline: &Pseudocode,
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
    result: &mut Pseudocode,
    baseline: &Pseudocode,
    knowledge: &crate::knowledge::Knowledge,
) {
    if let Err(error) = comments::apply_locals(result, baseline, knowledge) {
        result
            .warnings
            .push(format!("Saved local comments were not applied: {error}"));
    }
}

fn function_comment(
    result: &mut Pseudocode,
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
    baseline: &Pseudocode,
) -> Result<(Vec<kirin_domain::pseudocode::Annotation>, Vec<String>), String> {
    use crate::knowledge::Property;
    use kirin_domain::pseudocode::Annotation;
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
    Ok((annotations, warnings))
}

/// Convert line mappings to one address selection, including the final instruction's bytes.
/// Sparse mappings retain separate ranges; unrelated intervening code is excluded.
pub fn selection_for_text(
    result: &Pseudocode,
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
pub fn function_for_address(
    program: &Program,
    address: u64,
    preferred: Option<&Pseudocode>,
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
        let mut output = Pseudocode {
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
    fn comments_apply_only_to_mapped_statements_in_the_selected_function() {
        use crate::knowledge::{Knowledge, Property};
        use kirin_domain::pseudocode::Annotation;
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
        let baseline = Pseudocode {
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
        program::sample,
        pseudocode::{LineMapping, Pseudocode},
    };
    #[test]
    fn mapped_text_spans_include_complete_instructions_and_reject_stale_sources() {
        let program = sample();
        let mut code = Pseudocode {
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
