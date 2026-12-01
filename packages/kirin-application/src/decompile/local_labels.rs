//! Local-variable rename edits anchored to resolved engine variable identities.
use super::{fields, labels, symbols};
use crate::knowledge::Knowledge;
use kirin_domain::{decompiler::DecompilerOutput, program::Program};

pub(super) fn apply(
    result: &mut DecompilerOutput,
    baseline: &DecompilerOutput,
    program: &Program,
    knowledge: &Knowledge,
    proposed: Option<(&str, &str)>,
) -> Result<(), String> {
    let resolved = knowledge.resolve_local_names(baseline)?;
    result
        .warnings
        .retain(|warning| !warning.starts_with("Saved local label ‘"));
    let mut names: std::collections::BTreeMap<usize, String> = resolved
        .names
        .into_iter()
        .filter_map(|record| {
            baseline
                .variables
                .iter()
                .position(|variable| {
                    crate::knowledge::locals::evidence(variable) == record.evidence
                })
                .map(|index| (index, record.name))
        })
        .collect();
    // Beneath them, the debug info's names for stack locals (C debug info,
    // whose locals the engine is not given), found in this output by stack
    // offset, since a debug-info type may have resized them.
    let from_debug: std::collections::BTreeMap<usize, String> = program
        .debug
        .from_kirin()
        .then(|| program.debug.locals.get(&result.function.virtual_address))
        .flatten()
        .map(|locals| {
            result
                .variables
                .iter()
                .enumerate()
                .filter_map(|(index, variable)| {
                    super::debug_local(locals, result, variable)
                        .map(|local| (index, local.name.clone()))
                })
                .collect()
        })
        .unwrap_or_default();
    let proposed_variable = if let Some((selector, name)) = proposed {
        let baseline_fields = fields::local_fields(baseline)?;
        let mut targets = baseline_fields
            .iter()
            .filter(|field| field.selector == selector)
            .map(|field| field.variable)
            .collect::<std::collections::BTreeSet<_>>();
        if targets.len() != 1 {
            return Err("Original local selector is absent or ambiguous".into());
        }
        let variable = targets.pop_first().unwrap();
        names.insert(
            variable,
            if name.is_empty() {
                selector.into()
            } else {
                name.into()
            },
        );
        Some(variable)
    } else {
        None
    };
    if names.is_empty() && from_debug.is_empty() {
        return Ok(());
    }
    let fields = fields::local_fields(result)?;
    result.identifiers.locals = Some(fields.clone());
    if result.identifiers.references.is_none() {
        result.identifiers.references =
            Some(super::references::resolve(result, program, Some(knowledge)));
    }
    if result.identifiers.declaration.is_none() {
        result.identifiers.declaration = labels::declaration_name(result).ok();
    }
    if result.identifiers.bindings.is_none() {
        result.identifiers.bindings =
            Some(super::calls::resolve(result, program, |_| None).bindings);
    }
    let mut identities = std::collections::BTreeMap::new();
    let mut replacements = Vec::new();
    let mut matched = std::collections::BTreeSet::new();
    for field in &fields {
        let identity = identities.entry(field.variable).or_insert_with(|| {
            fields::original_local(baseline, result, field)
                .ok()
                .and_then(|(variable, _)| {
                    baseline
                        .variables
                        .iter()
                        .position(|candidate| *candidate == variable)
                })
        });
        let saved = identity.and_then(|variable| Some((variable, names.get(&variable)?)));
        let (variable, name) = match saved {
            Some((variable, name)) => {
                matched.insert(variable);
                (Some(variable), name)
            }
            None => match from_debug.get(&field.variable) {
                Some(name) => (None, name),
                None => continue,
            },
        };
        if let Err(error) = labels::validate_local_label(name).and_then(|_| {
            symbols::validate_local_reference_collisions(result, program, knowledge, name)
        }) {
            if proposed_variable.is_some() && proposed_variable == variable {
                return Err(error.into());
            }
            // A debug-info name that would collide stays the engine's.
            if variable.is_none() {
                continue;
            }
            let warning = format!("Saved local label ‘{name}’ was not applied: {error}");
            if !result.warnings.contains(&warning) {
                result.warnings.push(warning);
            }
            continue;
        }
        replacements.push((field.range.clone(), name.clone()));
    }
    if proposed_variable.is_some_and(|variable| !matched.contains(&variable)) {
        return Err("The local identifier could not be resolved in the current output".into());
    }
    for (variable, name) in &names {
        if !matched.contains(variable) {
            let warning = format!(
                "Saved local label ‘{name}’ has no uniquely resolved occurrence in this output"
            );
            if !result.warnings.contains(&warning) {
                result.warnings.push(warning);
            }
        }
    }
    let mut bindings = result.identifiers.bindings.clone().unwrap_or_default();
    for (range, _) in &replacements {
        bindings.remove(&result.code[range.clone()]);
    }
    for (_, name) in &replacements {
        bindings.insert(name.clone());
    }
    replacements.sort_by_key(|(range, _)| range.start);
    for (range, name) in replacements.into_iter().rev() {
        if result
            .comments
            .iter()
            .any(|comment| comment.range.start < range.end && range.start < comment.range.end)
        {
            return Err("Local label overlaps an annotation".into());
        }
        result.identifiers.replace(range.clone(), name.len());
        result.shift_tokens(range.clone(), name.len());
        result.code.replace_range(range.clone(), &name);
        for comment in &mut result.comments {
            if comment.range.start >= range.end {
                comment.range = comment.range.start - range.len() + name.len()
                    ..comment.range.end - range.len() + name.len();
            }
        }
    }
    result.identifiers.bindings = Some(bindings);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn language_specific_selector_changes_keep_the_same_durable_variable_record() {
        let program = kirin_domain::program::sample();
        let baseline = DecompilerOutput {
            tokens: Vec::new(),
            rejected: Vec::new(),
            types: Vec::new(),
            function: program.location(0x1000),
            revision: program.revision,
            name: "main".into(),
            language: "c".into(),
            code: "long main(long a0) { return a0; }".into(),
            variables: vec![kirin_domain::decompiler::Variable {
                ty: None,
                name: "param_1".into(),
                kind: "arg".into(),
                arg_index: Some(0),
                stack_offset: None,
                size: 8,
                line_numbers: vec![1],
                addresses: vec![0x1001],
            }],
            mappings: Vec::new(),
            comments: Vec::new(),
            warnings: Vec::new(),
            body: Vec::new(),
            identifiers: Default::default(),
        };
        let path = std::env::temp_dir().join(format!(
            "kirin-selector-language-{}-{}.kirin",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let knowledge = Knowledge::load_at(&program, None, path.clone())
            .unwrap()
            .edit_local_name(
                0,
                &program,
                &baseline,
                &baseline.variables[0],
                "a0",
                "input.part.0",
            )
            .unwrap();
        let mut rust = baseline.clone();
        rust.language = "rust".into();
        rust.code = "fn main(argument: i64) -> i64 { argument }".into();
        let mut display = rust.clone();
        apply(&mut display, &rust, &program, &knowledge, None).unwrap();
        assert!(
            fields::local_fields(&display)
                .unwrap()
                .iter()
                .all(|field| &display.code[field.range.clone()] == "input.part.0")
        );
        let knowledge = knowledge
            .edit_local_name(
                knowledge.revision(),
                &program,
                &rust,
                &rust.variables[0],
                "argument",
                "input::値",
            )
            .unwrap();
        let records = knowledge.local_names(&rust.function).unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].selector, "a0");
        assert_eq!(records[0].name, "input::値");
        let mut display = rust.clone();
        apply(&mut display, &rust, &program, &knowledge, None).unwrap();
        assert!(
            fields::local_fields(&display)
                .unwrap()
                .iter()
                .all(|field| &display.code[field.range.clone()] == "input::値")
        );
        let knowledge = knowledge
            .edit_local_name(
                knowledge.revision(),
                &program,
                &rust,
                &rust.variables[0],
                "argument",
                "",
            )
            .unwrap();
        assert!(knowledge.local_names(&rust.function).unwrap().is_empty());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn c_rust_and_go_local_labels_preserve_inventory_occurrences_and_reopen() {
        for json in [
            include_str!("../../tests/fixtures/identifiers/c-read_line.part.0.json"),
            include_str!("../../tests/fixtures/identifiers/rust-read_line.part.0.json"),
            include_str!("../../tests/fixtures/identifiers/go-read_line.part.0.json"),
        ] {
            let response: serde_json::Value = serde_json::from_str(json).unwrap();
            let function = &response["functions"][0];
            let program = kirin_domain::program::sample();
            let baseline = DecompilerOutput {
                tokens: Vec::new(),
                rejected: Vec::new(),
                types: Vec::new(),
                function: program.location(0x1000),
                revision: program.revision,
                name: function["name"].as_str().unwrap().into(),
                language: response["language"]
                    .as_str()
                    .unwrap()
                    .trim_end_matches("-language")
                    .into(),
                code: function["code"].as_str().unwrap().into(),
                variables: serde_json::from_value(function["variables"].clone()).unwrap(),
                mappings: Vec::new(),
                comments: Vec::new(),
                warnings: Vec::new(),
                body: Vec::new(),
                identifiers: Default::default(),
            };
            let path = std::env::temp_dir().join(format!(
                "kirin-local-labels-{}-{}-{}.kirin",
                baseline.language,
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            let mut knowledge = Knowledge::load_at(&program, None, path.clone()).unwrap();
            let variable = &baseline.variables[0];
            for name in ["read.part.0", "pkg::読み込み", "r#type", "int"] {
                knowledge
                    .edit_local_name(
                        knowledge.revision(),
                        &program,
                        &baseline,
                        variable,
                        "v1",
                        name,
                    )
                    .unwrap();
                knowledge = Knowledge::load_at(&program, None, path.clone()).unwrap();
                let mut display = baseline.clone();
                apply(&mut display, &baseline, &program, &knowledge, None).unwrap();
                let fields = fields::local_fields(&display).unwrap();
                assert_eq!(fields.len(), 2);
                assert!(fields.iter().all(|field| field.variable == 0
                    && field.selector == "v1"
                    && &display.code[field.range.clone()] == name));
                assert_eq!(display.variables, baseline.variables);
                assert_eq!(
                    super::super::references::resolve(&display, &program, Some(&knowledge))[0]
                        .target,
                    super::super::references::Target::Declaration(fields[0].range.clone())
                );
                assert!(
                    display
                        .identifiers
                        .bindings
                        .as_ref()
                        .unwrap()
                        .contains(name)
                );
                assert!(display.warnings.is_empty(), "{:?}", display.warnings);
                apply(
                    &mut display,
                    &baseline,
                    &program,
                    &knowledge,
                    Some(("v1", "restored.part.0")),
                )
                .unwrap();
                assert!(
                    fields::local_fields(&display)
                        .unwrap()
                        .iter()
                        .all(|field| &display.code[field.range.clone()] == "restored.part.0")
                );
            }
            knowledge = knowledge
                .edit_local_name(
                    knowledge.revision(),
                    &program,
                    &baseline,
                    variable,
                    "v1",
                    "",
                )
                .unwrap();
            let mut display = baseline.clone();
            apply(&mut display, &baseline, &program, &knowledge, None).unwrap();
            assert_eq!(display.code, baseline.code);
            std::fs::remove_file(path).unwrap();
        }
    }
}
