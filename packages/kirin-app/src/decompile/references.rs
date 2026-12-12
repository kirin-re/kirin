//! References of decompiler tokens.
//!
//! Kirin maps decompiler tokens to the native addresses and declarations that they stand for.

use kirin_core::{
    decompiler::{DecompilerOutput, TokenKind},
    program::{Program, ReferenceKind},
};
use std::collections::{BTreeMap, BTreeSet};

pub use kirin_core::decompiler::identifiers::{Reference, Target};

/// Returns the native references in `result`.
///
/// Each engine token can stand for a callee, a global, a goto label, or a generated data name.
/// A local use links to the declaration of its variable. References already filled in on
/// `result` are returned as they are.
///
/// Returns no references if `result` comes from another image, address space, or program
/// revision.
pub fn resolve(result: &DecompilerOutput, program: &Program) -> Vec<Reference> {
    if result.function.image != program.image
        || result.function.address_space != program.address_space
        || result.revision != program.revision
    {
        return vec![];
    }
    if let Some(references) = &result.identifiers.references {
        return references.clone();
    }
    let mapped = |address: u64| {
        program
            .regions
            .iter()
            .any(|region| region.contains(address))
    };
    let slots: BTreeSet<u64> = program
        .linkage
        .imports
        .iter()
        .filter_map(|import| import.slot)
        .collect();
    let referenced = referenced(result, program);
    let mut references: Vec<_> = result
        .tokens
        .iter()
        .filter_map(|token| {
            let printed = result.code.get(token.range.clone())?;
            // A callee outside every region links only if it is an import slot that the engine
            // calls through, or if its name is a placeholder such as `sub_<hex>`.
            let callee = token.callee.filter(|address| {
                mapped(*address) || slots.contains(address) || super::symbols::placeholder(printed)
            });
            let global = token.global.filter(|address| mapped(*address));
            // The engine gives no global for a name it generated from an address. That name
            // counts only when the function references the address.
            let generated = (token.kind == TokenKind::Variable && token.variable.is_none())
                .then(|| generated_address(printed))
                .flatten()
                .filter(|address| mapped(*address) && referenced.contains(address));
            let label = label_address(printed).filter(|address| {
                program
                    .instructions
                    .binary_search_by_key(address, |instruction| instruction.address)
                    .is_ok()
                    && in_function(result, program, *address)
            });
            let address = callee.or(global).or(generated).or(label)?;
            Some(Reference {
                range: token.range.clone(),
                target: Target::Address(address),
            })
        })
        .collect();
    if let Ok(fields) = super::fields::local_fields(result) {
        let mut declarations = BTreeMap::new();

        // In `local_fields`, the declaration of each lexical binding comes before its uses. The
        // first range seen for a binding is therefore its declaration. Parameter names are
        // declarations too.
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
    references.sort_by_key(|reference| reference.range.start);
    references
}

// Returns the addresses that the instructions of the decompiled function read, write, or take.
// The body is the result's ranges, or the whole function when the result has no body.
fn referenced(result: &DecompilerOutput, program: &Program) -> BTreeSet<u64> {
    let accesses = |kind: ReferenceKind| {
        matches!(
            kind,
            ReferenceKind::Read | ReferenceKind::Write | ReferenceKind::Address
        )
    };
    let body = if result.body.is_empty() {
        program
            .function_at(result.function.virtual_address)
            .map(|function| function.start..function.end)
            .into_iter()
            .collect()
    } else {
        result.body.clone()
    };
    body.into_iter()
        .flat_map(|range| {
            let instructions = &program.instructions;
            let first = instructions.partition_point(|i| i.address < range.start);
            let last = instructions.partition_point(|i| i.address < range.end);
            &instructions[first..last]
        })
        .flat_map(|instruction| {
            instruction
                .memory_references
                .iter()
                .filter(|reference| accesses(reference.kind))
                .map(|reference| reference.address)
                .chain(
                    instruction
                        .target
                        .filter(|_| accesses(instruction.reference_kind)),
                )
        })
        .collect()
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

// Returns the address encoded in a name that the engine generated. Examples are `dat_<hex>` for
// unnamed data, `s_<hex>` for a string, and `sub_<hex>` for a function used as a value.
fn generated_address(name: &str) -> Option<u64> {
    let suffix = ["dat_", "s_", "sub_"]
        .iter()
        .find_map(|prefix| name.strip_prefix(prefix))?;
    if suffix.is_empty() || !suffix.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    u64::from_str_radix(suffix, 16).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::knowledge::Knowledge;
    use kirin_core::{
        decompiler::{Declaration, Variable},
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
            mappings: vec![],
            warnings: vec![],
            comments: vec![],
            variables: vec![],
        }
    }

    use super::super::fixtures::word_tokens as tokens;

    // Returns the program in which the instruction at 0x1009 reads `address`.
    fn reading(address: u64) -> Program {
        let mut program = kirin_core::program::sample();
        program
            .instructions
            .iter_mut()
            .find(|instruction| instruction.address == 0x1009)
            .unwrap()
            .memory_references
            .push(MemoryReference {
                address,
                kind: ReferenceKind::Read,
                size: 0,
            });
        program
    }

    fn linked<'a>(result: &'a DecompilerOutput, program: &Program) -> Vec<(&'a str, Target)> {
        resolve(result, program)
            .into_iter()
            .map(|reference| (&result.code[reference.range], reference.target))
            .collect()
    }

    #[test]
    fn engine_tokens_link_callees_globals_and_generated_names() {
        let program = reading(0x2000);
        let code = "long main() {\n return helper() + greeting + dat_2000 + dat_2001 + other;\n}";
        let mut result = output(&program, code);
        let mut helper = tokens(code, "helper", TokenKind::Function);
        helper[0].callee = Some(0x1040);
        let mut greeting = tokens(code, "greeting", TokenKind::Variable);
        greeting[0].global = Some(0x2000);
        result.tokens = [
            helper,
            greeting,
            tokens(code, "dat_2000", TokenKind::Variable),
            tokens(code, "dat_2001", TokenKind::Variable),
            tokens(code, "other", TokenKind::Variable),
        ]
        .concat();
        result.tokens.sort_by_key(|token| token.range.start);

        // `dat_2001` is an address that the function never references.
        assert_eq!(
            linked(&result, &program),
            [
                ("helper", Target::Address(0x1040)),
                ("greeting", Target::Address(0x2000)),
                ("dat_2000", Target::Address(0x2000)),
            ]
        );

        result.revision += 1;
        assert!(resolve(&result, &program).is_empty());
    }

    #[test]
    fn functions_used_as_values_link_by_their_generated_name() {
        let mut program = kirin_core::program::sample();
        program
            .instructions
            .iter_mut()
            .find(|i| i.address == 0x1009)
            .unwrap()
            .memory_references
            .push(MemoryReference {
                address: 0x1040,
                kind: ReferenceKind::Address,
                size: 0,
            });
        let code = "long main() {\n start(sub_1040);\n}";
        let mut result = output(&program, code);
        result.tokens = tokens(code, "sub_1040", TokenKind::Variable);
        assert_eq!(
            linked(&result, &program),
            [("sub_1040", Target::Address(0x1040))]
        );

        // A local that the engine indexes is never a generated name.
        result.tokens[0].variable = Some(0);
        assert!(resolve(&result, &program).is_empty());
    }

    #[test]
    fn tail_calls_link_by_the_engine_callee() {
        let mut program = kirin_core::program::sample();
        program.functions[0].name = "memset".into();

        // A jump is not a call, so this line has no native call target.
        let code = "void f(void) {\n  memset(0,0,8);\n}";
        let mut result = output(&program, code);
        result.tokens = tokens(code, "memset", TokenKind::Function);
        result.tokens[0].callee = Some(0x1000);
        assert_eq!(
            linked(&result, &program),
            [("memset", Target::Address(0x1000))]
        );

        // A callee outside mapped memory is not linked. Ctrl+click explains it instead.
        result.tokens[0].callee = Some(0x9000_0000);
        assert!(resolve(&result, &program).is_empty());
    }

    #[test]
    fn local_uses_go_to_the_resolved_declaration() {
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
        let mut result = super::super::fixtures::c_tokens(result);

        let references = resolve(&result, &program);
        assert_eq!(references.len(), 2);

        for reference in references {
            let Target::Declaration(declaration) = reference.target else {
                panic!("Expected local declaration");
            };
            assert!(declaration.start < reference.range.start);
            assert_eq!(result.code[declaration], result.code[reference.range]);
        }

        // Two variables of the same name are not linked.
        result.variables.push(result.variables[1].clone());
        let result = super::super::fixtures::c_tokens(result);
        assert_eq!(linked(&result, &program).len(), 1);
    }

    #[test]
    fn goto_labels_resolve_to_instructions_in_this_function_and_rename_together() {
        let program = kirin_core::program::sample();
        let code = "long main(long a0) {\n  if (a0) goto label_1004;\n  goto label_1003;\nlabel_1004:\n  goto label_1040;\n  return a0;\n}";
        let mut result = output(&program, code);
        let mut parameter = tokens(code, "a0", TokenKind::Variable);
        parameter[0].declaration = Some(Declaration::Param);
        result.tokens = [
            parameter,
            tokens(code, "label_1004", TokenKind::Syntax),
            tokens(code, "label_1003", TokenKind::Syntax),
            tokens(code, "label_1040", TokenKind::Syntax),
        ]
        .concat();
        result.tokens.sort_by_key(|token| token.range.start);

        // label_1003 is not an instruction start, and label_1040 is in another function.
        assert_eq!(
            linked(&result, &program)
                .into_iter()
                .filter(|(_, target)| matches!(target, Target::Address(_)))
                .collect::<Vec<_>>(),
            [
                ("label_1004", Target::Address(0x1004)),
                ("label_1004", Target::Address(0x1004))
            ]
        );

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
