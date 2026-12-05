//! Resolves the callees of printed calls from output syntax and native direct-call targets.
//!
//! A call resolves only when its line maps to exactly one direct-call target whose name
//! matches the printed callee, and the printed name is not a local binding.

use kirin_core::{
    decompiler::DecompilerOutput,
    program::{Program, ReferenceKind},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};

// Calls resolved in a decompiler output.
#[derive(Default)]
pub(super) struct Resolved {
    // Byte range of each resolved callee name in the code, with the callee address.
    pub(super) calls: Vec<(Range<usize>, u64)>,
    // Names the code binds locally, such as parameters, which shadow function names.
    pub(super) bindings: BTreeSet<String>,
}

// Resolves the calls printed in `result`. `known_name` gives saved names for functions,
// which the printed code may use. Returns nothing if `result` is not for this program
// revision or cannot be parsed.
pub(super) fn resolve(
    result: &DecompilerOutput,
    program: &Program,
    known_name: impl Fn(u64) -> Option<String>,
) -> Resolved {
    if result.function.image != program.image
        || result.function.address_space != program.address_space
        || result.revision != program.revision
    {
        return Resolved::default();
    }
    let known_names: Vec<_> = program
        .functions
        .iter()
        .filter_map(|function| known_name(function.start))
        .collect();
    let Ok(tree) = super::syntax::parse(
        result,
        program
            .functions
            .iter()
            .map(|function| function.name.as_str())
            .chain(known_names.iter().map(String::as_str)),
    ) else {
        return Resolved::default();
    };
    let mut calls = vec![];
    let bindings = super::syntax::bindings(result, &tree);
    let mut nodes = vec![tree.root_node()];

    while let Some(node) = nodes.pop() {
        if matches!(result.language.as_str(), "c" | "rust" | "go")
            && node.kind() == "call_expression"
            && let Some(function) = node.child_by_field_name("function")
            && let Some(root) = super::syntax::reference_root(&result.language, function)
        {
            calls.push((
                function.byte_range(),
                function.start_position().row + 1,
                root.byte_range(),
            ));
        }
        let mut cursor = node.walk();
        nodes.extend(node.named_children(&mut cursor));
    }
    let instructions: BTreeMap<_, _> = program
        .instructions
        .iter()
        .filter(|instruction| instruction.reference_kind == ReferenceKind::Call)
        .filter_map(|instruction| {
            instruction
                .target
                .map(|target| (instruction.address, target))
        })
        .collect();
    let functions: BTreeMap<_, _> = program
        .functions
        .iter()
        .map(|function| (function.start, function.name.as_str()))
        .collect();
    let mut targets: BTreeMap<usize, BTreeSet<u64>> = BTreeMap::new();

    for mapping in &result.mappings {
        for address in &mapping.addresses {
            if let Some(target) = instructions.get(address) {
                targets.entry(mapping.line).or_default().insert(*target);
            }
        }
    }
    let calls = calls
        .into_iter()
        .filter_map(|(range, line, root)| {
            let printed = &result.code[range.clone()];
            if bindings.contains(printed) || bindings.contains(&result.code[root]) {
                return None;
            }
            let mut candidates = targets.get(&line)?.iter().copied().filter(|target| {
                functions.get(target).is_some_and(|name| {
                    kirin_analysis::identifier::reference_matches(
                        &result.language,
                        name,
                        &result.name,
                        printed,
                    ) || known_name(*target).as_deref() == Some(printed)
                })
            });
            let target = candidates.next()?;
            if candidates.next().is_some() {
                return None;
            }
            Some((range, target))
        })
        .collect();
    Resolved { calls, bindings }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kirin_core::decompiler::LineMapping;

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
            variables: vec![],
            comments: vec![],
            warnings: vec![],
        }
    }

    #[test]
    fn calls_need_matching_native_targets_and_do_not_bind_local_function_pointers() {
        let mut program = kirin_core::program::sample();
        let result = output(
            &program,
            "int main(void) {\n return helper(); /* helper */\n}",
        );
        let calls = resolve(&result, &program, |_| None).calls;
        assert_eq!(calls.len(), 1);
        assert_eq!(&result.code[calls[0].0.clone()], "helper");
        assert_eq!(calls[0].1, 0x1040);
        let shadowed = output(
            &program,
            "int main(int (*helper)(void)) {\n return helper();\n}",
        );
        assert!(resolve(&shadowed, &program, |_| None).calls.is_empty());
        let mismatch = output(&program, "int main(void) {\n return unknown();\n}");
        assert!(resolve(&mismatch, &program, |_| None).calls.is_empty());
        program
            .instructions
            .iter_mut()
            .find(|i| i.address == 0x1009)
            .unwrap()
            .reference_kind = ReferenceKind::Branch;

        assert!(resolve(&result, &program, |_| None).calls.is_empty());
    }

    #[test]
    fn rust_and_go_calls_require_native_evidence_and_unshadowed_bindings() {
        let program = kirin_core::program::sample();

        for (language, code, shadowed) in [
            (
                "rust",
                "fn main() {\n helper();\n}",
                "fn main(helper: fn()) {\n helper();\n}",
            ),
            (
                "go",
                "func main() {\n helper()\n}",
                "func main(helper func()) {\n helper()\n}",
            ),
        ] {
            let mut result = output(&program, code);
            result.language = language.into();
            let calls = resolve(&result, &program, |_| None).calls;
            assert_eq!(calls.len(), 1, "{language}");
            assert_eq!(&result.code[calls[0].0.clone()], "helper");
            assert_eq!(calls[0].1, 0x1040);
            result.code = shadowed.into();
            assert!(
                resolve(&result, &program, |_| None).calls.is_empty(),
                "{language}"
            );
            result.code = code.into();
            result.mappings.clear();
            assert!(
                resolve(&result, &program, |_| None).calls.is_empty(),
                "{language}"
            );
        }
    }

    #[test]
    fn qualified_calls_do_not_follow_local_receivers() {
        let mut program = kirin_core::program::sample();
        program.functions[1].name = "pkg::helper".into();

        for (language, code, shadowed) in [
            (
                "rust",
                "fn main() {\n pkg::helper();\n}",
                "fn main(pkg: i64) {\n pkg::helper();\n}",
            ),
            (
                "go",
                "func main() {\n pkg.helper()\n}",
                "func main(pkg Package) {\n pkg.helper()\n}",
            ),
        ] {
            let mut result = output(&program, code);
            result.language = language.into();
            let calls = resolve(&result, &program, |_| None).calls;
            assert_eq!(calls.len(), 1, "{language}");
            assert_eq!(calls[0].1, 0x1040);
            result.code = shadowed.into();
            assert!(resolve(&result, &program, |_| None).calls.is_empty());
        }
    }

    #[test]
    fn captured_rust_and_go_compiler_suffix_calls_resolve_whole_paths() {
        for json in [
            include_str!("../../tests/fixtures/identifiers/rust-caller.json"),
            include_str!("../../tests/fixtures/identifiers/go-caller.json"),
        ] {
            let captured: serde_json::Value = serde_json::from_str(json).unwrap();
            let function = &captured["functions"][0];
            let mut program = kirin_core::program::sample();
            let call = program
                .instructions
                .iter_mut()
                .find(|i| i.address == 0x1009)
                .unwrap();
            call.address = 0x401000;
            call.target = Some(0x401006);
            program.functions[1].start = 0x401006;
            program.functions[1].end = 0x401009;
            program.functions[1].name = "read_line.part.0".into();
            let mut result = output(&program, function["code"].as_str().unwrap());
            result.name = function["name"].as_str().unwrap().into();
            result.language = captured["language"]
                .as_str()
                .unwrap()
                .trim_end_matches("-language")
                .into();
            result.function = program.location(0x401000);
            result.mappings = function["line_mappings"]
                .as_array()
                .unwrap()
                .iter()
                .map(|mapping| LineMapping {
                    line: mapping["line_number"].as_u64().unwrap() as usize,
                    addresses: serde_json::from_value(mapping["addresses"].clone()).unwrap(),
                })
                .collect();
            let calls = resolve(&result, &program, |_| None).calls;
            assert_eq!(calls.len(), 1, "{}", result.language);
            assert_eq!(calls[0].1, 0x401006);
            assert_eq!(
                &result.code[calls[0].0.clone()],
                if result.language == "rust" {
                    "read_line_part_0"
                } else {
                    "read_line.part._kuna_ident_30"
                }
            );

            // Different native names can print identically. Never choose one by spelling.
            let mut competing = program
                .instructions
                .iter()
                .find(|i| i.address == 0x401000)
                .unwrap()
                .clone();
            competing.address += 1;
            competing.target = Some(0x1040);
            program.instructions.push(competing);
            let mut function = program.functions[1].clone();
            function.start = 0x1040;
            function.name = if result.language == "rust" {
                "read_line_part_0"
            } else {
                "read_line::part::0"
            }
            .into();
            program.functions.push(function);
            result.mappings[0].addresses.push(0x401001);
            assert!(resolve(&result, &program, |_| None).calls.is_empty());
        }
    }

    #[test]
    fn alias_collisions_and_unmapped_calls_remain_unresolved() {
        let mut program = kirin_core::program::sample();
        let mut result = output(&program, "int main(void) {\n return shared();\n}");
        let mut other = program
            .instructions
            .iter()
            .find(|i| i.address == 0x1009)
            .unwrap()
            .clone();
        other.address = 0x1010;
        other.target = Some(0x1000);
        program.instructions.push(other);
        result.mappings[0].addresses.push(0x1010);
        assert!(
            resolve(&result, &program, |_| Some("shared".into()))
                .calls
                .is_empty()
        );

        result.mappings.clear();
        assert!(
            resolve(&result, &program, |_| Some("shared".into()))
                .calls
                .is_empty()
        );
    }
}
