//! Maps decompiler tokens to clickable native addresses using syntax and analysis evidence.

use crate::{knowledge::Knowledge, symbols};
use kirin_core::{
    decompiler::DecompilerOutput,
    program::{Program, ReferenceKind},
};
use std::collections::{BTreeMap, BTreeSet};

pub use kirin_core::decompiler::identifiers::{Reference, Target};

/// Returns the native references in `result`.
pub fn resolve(
    result: &DecompilerOutput,
    program: &Program,
    knowledge: Option<&Knowledge>,
) -> Vec<Reference> {
    if result.function.image != program.image
        || result.function.address_space != program.address_space
        || result.revision != program.revision
    {
        return vec![];
    }
    if let Some(references) = &result.identifiers.references {
        return references.clone();
    }
    let calls = super::calls::resolve(result, program, |address| {
        symbols::user_name(program, knowledge, address).map(str::to_owned)
    });
    let mut references: Vec<_> = calls
        .calls
        .into_iter()
        .map(|(range, address)| Reference {
            range,
            target: Target::Address(address),
        })
        .collect();
    // The engine names the global behind each variable token it prints
    // (checked against the text): the surest link, whatever the global is
    // called and wherever inside it the code reads.
    for token in &result.tokens {
        let Some(address) = token.global else {
            continue;
        };
        let Some(printed) = result.code.get(token.range.clone()) else {
            continue;
        };
        if kirin_core::types::identifier(printed)
            && program
                .regions
                .iter()
                .any(|region| region.contains(address))
            && !calls.bindings.contains(printed)
        {
            references.push(Reference {
                range: token.range.clone(),
                target: Target::Address(address),
            });
        }
    }

    // Every other callee links by the token's callee: a tail call is a jump,
    // which the native call targets above do not cover. So does a callee the
    // engine named only by its address (an object's external, which is no
    // function in the listing), and an import's slot the engine calls
    // through (a Mach-O stub's jump), which it names after the import as if
    // it were the function.
    let slots: BTreeSet<u64> = program
        .linkage
        .imports
        .iter()
        .filter_map(|import| import.slot)
        .collect();
    for token in &result.tokens {
        let Some(address) = token.callee else {
            continue;
        };
        let Some(printed) = result.code.get(token.range.clone()) else {
            continue;
        };
        if (super::symbols::placeholder(printed)
            || slots.contains(&address)
            || program
                .regions
                .iter()
                .any(|region| region.contains(address)))
            && !calls.bindings.contains(printed)
            && !references
                .iter()
                .any(|reference| reference.range == token.range)
        {
            references.push(Reference {
                range: token.range.clone(),
                target: Target::Address(address),
            });
        }
    }
    if let Ok(fields) = super::fields::local_fields(result) {
        let mut declarations = BTreeMap::new();

        // local_fields returns the declaration first, then uses, for each unique
        // lexical binding. Parameter names are declarations too.
        for field in fields {
            let declaration = declarations
                .entry((field.variable, field.selector))
                .or_insert_with(|| field.range.clone());
            if *declaration != field.range {
                references.push(Reference {
                    range: field.range,
                    target: Target::Declaration(declaration.clone()),
                });
            }
        }
    }
    let Ok(tree) = super::syntax::parse(
        result,
        program
            .functions
            .iter()
            .map(|function| function.name.as_str()),
    ) else {
        return references;
    };
    let instructions: BTreeMap<_, _> = program
        .instructions
        .iter()
        .map(|instruction| (instruction.address, instruction))
        .collect();
    let mut targets: BTreeMap<usize, BTreeSet<u64>> = BTreeMap::new();

    for mapping in &result.mappings {
        for address in &mapping.addresses {
            let Some(instruction) = instructions.get(address) else {
                continue;
            };
            let line = targets.entry(mapping.line).or_default();
            line.extend(
                instruction
                    .memory_references
                    .iter()
                    .filter(|reference| {
                        matches!(
                            reference.kind,
                            ReferenceKind::Read | ReferenceKind::Write | ReferenceKind::Address
                        )
                    })
                    .map(|reference| reference.address),
            );
            if matches!(
                instruction.reference_kind,
                ReferenceKind::Read | ReferenceKind::Write | ReferenceKind::Address
            ) {
                line.extend(instruction.target);
            }
        }
    }
    let function_targets: BTreeSet<_> = program
        .functions
        .starting_at(result.function.virtual_address)
        .into_iter()
        .flat_map(|function| {
            program.instructions.iter().filter(move |instruction| {
                if result.body.is_empty() {
                    instruction.address >= function.start && instruction.address < function.end
                } else {
                    result.contains_address(instruction.address)
                }
            })
        })
        .flat_map(|instruction| {
            instruction
                .memory_references
                .iter()
                .filter(|reference| {
                    matches!(
                        reference.kind,
                        ReferenceKind::Read | ReferenceKind::Write | ReferenceKind::Address
                    )
                })
                .map(|reference| reference.address)
                .chain(instruction.target.filter(|_| {
                    matches!(
                        instruction.reference_kind,
                        ReferenceKind::Read | ReferenceKind::Write | ReferenceKind::Address
                    )
                }))
        })
        .collect();
    let mut nodes = vec![tree.root_node()];

    while let Some(node) = nodes.pop() {
        // Goto targets and label definitions name a code address inside this
        // function. The engine spells them `label_<hex>`; the address must be a
        // decoded instruction in the decompiled body before it is trusted.
        if matches!(node.kind(), "statement_identifier" | "label_name") {
            if let Some(address) = label_address(&result.code[node.byte_range()])
                && program
                    .instructions
                    .binary_search_by_key(&address, |instruction| instruction.address)
                    .is_ok()
                && in_function(result, program, address)
            {
                references.push(Reference {
                    range: node.byte_range(),
                    target: Target::Address(address),
                });
            }
            continue;
        }
        if let Some(root) = super::syntax::reference_root(&result.language, node)
            && !node.parent().is_some_and(|parent| {
                matches!(parent.kind(), "scoped_identifier" | "selector_expression")
            })
        {
            let printed = &result.code[node.byte_range()];
            if !calls.bindings.contains(printed)
                && !calls.bindings.contains(&result.code[root.byte_range()])
                && !references.iter().any(|reference| {
                    reference.range.start <= node.start_byte()
                        && node.end_byte() <= reference.range.end
                })
            {
                let names = |address: u64| {
                    symbols::name(program, None, address).is_some_and(|name| {
                        kirin_analysis::identifier::reference_matches(
                            &result.language,
                            name,
                            &result.name,
                            printed,
                        )
                    }) || symbols::user_name(program, knowledge, address) == Some(printed)
                        || generated_address(printed) == Some(address)
                };
                let mut candidates_on_line = targets
                    .get(&(node.start_position().row + 1))
                    .cloned()
                    .unwrap_or_default();
                // Some names are trusted from anywhere in the function, because the engine may
                // fold the instruction that references them into another statement's mapping:
                // generated data names, user names, and the start of a function, such as one
                // whose address is passed as a call argument.
                candidates_on_line.extend(function_targets.iter().copied().filter(|address| {
                    generated_address(printed) == Some(*address)
                        || symbols::user_name(program, knowledge, *address) == Some(printed)
                        || program.functions.starting_at(*address).is_some()
                }));
                let mut candidates = candidates_on_line.iter().copied().filter(|address| {
                    program
                        .regions
                        .iter()
                        .any(|region| region.contains(*address))
                        && names(*address)
                });
                if let Some(address) = candidates.next()
                    && candidates.next().is_none()
                {
                    references.push(Reference {
                        range: node.byte_range(),
                        target: Target::Address(address),
                    });
                }
            }
        }
        let mut cursor = node.walk();
        nodes.extend(node.named_children(&mut cursor));
    }
    references.sort_by_key(|reference| reference.range.start);
    references
}

fn label_address(name: &str) -> Option<u64> {
    let suffix = name.strip_prefix("label_")?;
    if suffix.is_empty() || !suffix.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    u64::from_str_radix(suffix, 16).ok()
}

fn in_function(result: &DecompilerOutput, program: &Program, address: u64) -> bool {
    if result.body.is_empty() {
        program
            .function_at(result.function.virtual_address)
            .is_some_and(|function| function.start <= address && address < function.end)
    } else {
        result.contains_address(address)
    }
}

// Kuna emits these identifiers for unnamed data/string storage. Require a full
// hexadecimal suffix and an independent native reference inside the owning
// function. Kuna may omit a folded load from the enclosing statement mapping.
// The apparent address in an arbitrary identifier is never sufficient.
pub(super) fn generated_address(name: &str) -> Option<u64> {
    let suffix = name
        .strip_prefix("dat_")
        .or_else(|| name.strip_prefix("s_"))?;
    if suffix.is_empty() || !suffix.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    u64::from_str_radix(suffix, 16).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use kirin_core::{
        decompiler::{LineMapping, Variable},
        program::MemoryReference,
    };

    fn output(program: &Program, code: &str) -> DecompilerOutput {
        DecompilerOutput {
            tokens: Vec::new(),
            rejected: Vec::new(),
            types: Vec::new(),
            body: Vec::new(),
            identifiers: Default::default(),
            function: program.location(0x1000),
            revision: program.revision,
            name: "main".into(),
            language: "c".into(),
            code: code.into(),
            mappings: vec![LineMapping {
                line: 2,
                addresses: vec![0x1009],
            }],
            warnings: vec![],
            comments: vec![],
            variables: vec![],
        }
    }

    #[test]
    fn native_references_require_matching_syntax_names_and_unambiguous_evidence() {
        let mut program = kirin_core::program::sample();
        program
            .instructions
            .iter_mut()
            .find(|instruction| instruction.address == 0x1009)
            .unwrap()
            .memory_references
            .push(MemoryReference {
                address: 0x2000,
                kind: ReferenceKind::Read,
                size: 0,
            });

        let result = output(
            &program,
            "long main() {\n return helper() + greeting + unknown; /* helper greeting */\n}",
        );
        let references = resolve(&result, &program, None);

        assert_eq!(
            references
                .iter()
                .map(|reference| (&result.code[reference.range.clone()], &reference.target))
                .collect::<Vec<_>>(),
            [
                ("helper", &Target::Address(0x1040)),
                ("greeting", &Target::Address(0x2000)),
            ]
        );

        let generated = output(
            &program,
            "long main() {\n return dat_2000 + s_2000 + dat_2001 + dat_2000_tail;\n}",
        );
        let links = resolve(&generated, &program, None);

        assert_eq!(
            links
                .iter()
                .map(|link| &generated.code[link.range.clone()])
                .collect::<Vec<_>>(),
            ["dat_2000", "s_2000"]
        );
        assert!(
            links
                .iter()
                .all(|link| link.target == Target::Address(0x2000))
        );

        let mut folded = generated.clone();
        folded.mappings.clear();
        assert_eq!(resolve(&folded, &program, None).len(), 2);
        let mut outside = program.clone();
        outside
            .functions
            .iter_mut()
            .find(|function| function.start == 0x1000)
            .unwrap()
            .end = 0x1009;

        assert!(resolve(&folded, &outside, None).is_empty());
        let shadowed_generated = output(&program, "long main(long s_2000) {\n return s_2000;\n}");
        assert!(resolve(&shadowed_generated, &program, None).is_empty());
        let mut result = result.clone();
        result.mappings.clear();
        assert!(resolve(&result, &program, None).is_empty());
        let shadowed = output(&program, "long main(long greeting) {\n return greeting;\n}");
        assert!(resolve(&shadowed, &program, None).is_empty());
        let member = output(
            &program,
            "long main() {\n return obj.greeting + obj->greeting;\n}",
        );
        assert!(resolve(&member, &program, None).is_empty());
        let mut duplicate = program.data[0].clone();
        duplicate.address = 0x2001;
        program.data.push(duplicate);
        program
            .instructions
            .iter_mut()
            .find(|instruction| instruction.address == 0x1009)
            .unwrap()
            .memory_references
            .push(MemoryReference {
                address: 0x2001,
                kind: ReferenceKind::Read,
                size: 0,
            });

        let ambiguous = output(&program, "long main() {\n return greeting;\n}");
        assert!(resolve(&ambiguous, &program, None).is_empty());
    }

    #[test]
    fn function_addresses_link_without_evidence_on_their_line() {
        let mut program = kirin_core::program::sample();
        program
            .instructions
            .iter_mut()
            .find(|instruction| instruction.address == 0x1009)
            .unwrap()
            .memory_references
            .push(MemoryReference {
                address: 0x1040,
                kind: ReferenceKind::Address,
                size: 0,
            });
        // The engine folded the load of the address into the call, so no line maps it.
        let mut result = output(&program, "long main() {\n start(helper);\n}");
        result.mappings.clear();
        let start = result.code.find("helper").unwrap();
        assert_eq!(
            resolve(&result, &program, None),
            [Reference {
                range: start..start + 6,
                target: Target::Address(0x1040),
            }]
        );
        let shadowed = output(&program, "long main(long helper) {\n start(helper);\n}");
        assert!(resolve(&shadowed, &program, None).is_empty());
    }

    #[test]
    fn rust_and_go_globals_use_native_memory_evidence_and_ignore_members() {
        let mut program = kirin_core::program::sample();
        program
            .instructions
            .iter_mut()
            .find(|i| i.address == 0x1009)
            .unwrap()
            .memory_references
            .push(MemoryReference {
                address: 0x2000,
                kind: ReferenceKind::Read,
                size: 0,
            });

        for (language, code, shadowed, member) in [
            (
                "rust",
                "fn main() -> i64 {\n greeting + dat_2000\n}",
                "fn main(greeting: i64) -> i64 {\n greeting\n}",
                "fn main() -> i64 {\n obj.greeting\n}",
            ),
            (
                "go",
                "func main() int64 {\n return greeting + dat_2000\n}",
                "func main(greeting int64) int64 {\n return greeting\n}",
                "func main() int64 {\n return obj.greeting\n}",
            ),
        ] {
            let mut result = output(&program, code);
            result.language = language.into();
            let references = resolve(&result, &program, None);
            assert_eq!(references.len(), 2, "{language}");
            assert!(
                references
                    .iter()
                    .all(|r| r.target == Target::Address(0x2000))
            );
            result.code = shadowed.into();
            assert!(resolve(&result, &program, None).is_empty(), "{language}");
            result.code = member.into();
            assert!(resolve(&result, &program, None).is_empty(), "{language}");
        }
    }

    #[test]
    fn tail_calls_link_by_the_engine_callee() {
        use kirin_core::decompiler::{Token, TokenKind};
        let mut program = kirin_core::program::sample();
        program.functions[0].name = "memset".into();

        // A jump, not a call: no native call target on this line.
        let mut result = output(&program, "void f(void) {\n  memset(0,0,8);\n}");
        result.mappings.clear();
        let start = result.code.find("memset").unwrap();
        let callee = |address| Token {
            range: start..start + 6,
            kind: TokenKind::Function,
            address: None,
            callee: Some(address),
            variable: None,
            declaration: None,
            ty: None,
            field: None,
            global: None,
            split: None,
            union_edge: None,
            constant: None,
            call: None,
        };
        result.tokens = vec![callee(0x1000)];
        assert_eq!(
            resolve(&result, &program, None),
            vec![Reference {
                range: start..start + 6,
                target: Target::Address(0x1000),
            }]
        );

        // Not a named callee outside mapped memory: Ctrl+click explains it.
        result.tokens = vec![callee(0x9000_0000)];
        assert!(resolve(&result, &program, None).is_empty());
    }

    #[test]
    fn local_uses_go_to_the_resolved_declaration_and_stale_results_do_not_navigate() {
        let program = kirin_core::program::sample();
        let mut result = output(
            &program,
            "long main(long a0) {\nlong v1 = a0;\nreturn v1;\n}",
        );
        result.variables = vec![
            Variable {
                ty: None,
                name: "param_1".into(),
                kind: "arg".into(),
                arg_index: Some(0),
                stack_offset: None,
                size: 8,
                line_numbers: vec![],
                addresses: vec![0x1000],
            },
            Variable {
                ty: None,
                name: "v1".into(),
                kind: "register".into(),
                arg_index: None,
                stack_offset: None,
                size: 8,
                line_numbers: vec![],
                addresses: vec![0x1009],
            },
        ];

        let references = resolve(&result, &program, None);
        assert_eq!(references.len(), 2);

        for reference in references {
            let Target::Declaration(declaration) = reference.target else {
                panic!("Expected local declaration");
            };
            assert!(declaration.start < reference.range.start);
            assert_eq!(result.code[declaration], result.code[reference.range]);
        }

        result.revision += 1;
        assert!(resolve(&result, &program, None).is_empty());
        result.revision = program.revision;
        result.variables.push(result.variables[1].clone());
        let references = resolve(&result, &program, None);
        assert_eq!(references.len(), 1);
        assert_eq!(&result.code[references[0].range.clone()], "a0");
    }

    #[test]
    fn goto_labels_resolve_to_instructions_in_this_function_and_rename_together() {
        let program = kirin_core::program::sample();
        let code = "long main(long a0) {\n  if (a0) goto label_1004;\n  goto label_1003;\nlabel_1004:\n  goto label_1040;\n  return a0;\n}";
        let result = output(&program, code);
        let labels: Vec<_> = resolve(&result, &program, None)
            .into_iter()
            .filter_map(|reference| match reference.target {
                Target::Address(address) => Some((&code[reference.range], address)),
                _ => None,
            })
            .collect();

        // label_1003 is not an instruction start; label_1040 is another function.
        assert_eq!(labels, [("label_1004", 0x1004), ("label_1004", 0x1004)]);

        let path = std::env::temp_dir().join(format!(
            "kirin-goto-labels-{}.kirin",
            crate::scratch::unique()
        ));
        let knowledge = Knowledge::load_at(&program, None, path.clone()).unwrap();

        assert!(
            super::super::symbols::validate(&result, &program, &knowledge, 0x1004, "a0").is_err()
        );
        assert!(
            super::super::symbols::validate(&result, &program, &knowledge, 0x1004, "retry").is_ok()
        );

        let mut renamed = result.clone();
        super::super::symbols::apply(&mut renamed, &program, &knowledge, Some((0x1004, "retry")));
        assert_eq!(
            renamed.code,
            "long main(long a0) {\n  if (a0) goto retry;\n  goto label_1003;\nretry:\n  goto label_1040;\n  return a0;\n}"
        );

        // Saved names apply the same way on the next decompilation.
        let saved = knowledge
            .edit(
                0,
                &program,
                program.location(0x1004),
                crate::knowledge::Property::Name,
                "retry".into(),
            )
            .unwrap();
        let mut reopened = result.clone();
        super::super::symbols::apply(&mut reopened, &program, &saved, None);
        assert_eq!(reopened.code, renamed.code);
        let _ = std::fs::remove_file(path);
    }
}
