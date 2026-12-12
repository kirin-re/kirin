//! Local split tests.
//!
//! These tests split a value out of a merged decompiler variable (Ghidra's "Split Out As New
//! Variable"). The variable keeps its name, while the split value can be renamed. Undoing restores
//! the merged variable.

#![cfg(all(target_os = "linux", target_arch = "x86_64"))]
use kirin_analysis::{Cancellation, Engine};
use kirin_app::{
    decompile::{DecompileRequest, LocalRename, LocalSplit, fields},
    knowledge::Knowledge,
};
use kirin_core::decompiler::DecompilerOutput;
use std::{path::PathBuf, process::Command};

struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Returns the local names that the code declares in declaration order.
///
/// The declarations are the lines between the opening brace and the first blank line.
fn declared(output: &DecompilerOutput) -> Vec<String> {
    output
        .code
        .lines()
        .skip_while(|line| !line.starts_with('{'))
        .skip(1)
        .take_while(|line| !line.trim().is_empty())
        .filter_map(|line| {
            line.split(';')
                .next()?
                .split(|c: char| !(c.is_alphanumeric() || c == '_'))
                .rfind(|word| !word.is_empty())
                .map(str::to_owned)
        })
        .collect()
}

/// Returns the warnings about a saved record that no longer applies.
///
/// The warnings are picked out by the words "reconciliation" and "did not apply" in their text.
fn stale(output: &DecompilerOutput) -> Vec<&String> {
    output
        .warnings
        .iter()
        .filter(|w| w.contains("reconciliation") || w.contains("did not apply"))
        .collect()
}

#[test]
#[ignore = "requires kirin-engine and an x86-64 C toolchain"]
fn a_split_variable_keeps_its_name_and_the_new_one_takes_another() {
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "kirin-local-splits-{}",
        kirin_app::scratch::unique()
    )));
    std::fs::create_dir(&fixture.0).unwrap();
    let source = fixture.0.join("fixture.c");
    let binary = fixture.0.join("fixture.so");

    // `x` is set twice from the global `g`. The decompiler merges the two values into one
    // variable because both read `g`.
    std::fs::write(
        &source,
        "extern int g; extern void use(int); extern void step(void);\n\
         int f(int n) { int x = g; use(x); use(x + n); step();\n\
         x = g; use(x); use(x * n); return n; }\n",
    )
    .unwrap();

    assert!(
        Command::new("cc")
            .args(["-O2", "-shared", "-fPIC", "-Wl,--build-id=none"])
            .arg(&source)
            .arg("-o")
            .arg(&binary)
            .status()
            .unwrap()
            .success()
    );

    let program = Engine::discover()
        .analyze_with(&binary, None, &Default::default(), &Cancellation::default())
        .unwrap()
        .program;
    let function = program
        .functions
        .iter()
        .find(|function| function.name == "f")
        .unwrap()
        .start;
    let location = program.location(function);
    let path = fixture.0.join("project.kirin");
    let knowledge = Knowledge::load_at(&program, Some(&binary), path).unwrap();
    let request = DecompileRequest::default();
    let first = request
        .run_with_knowledge(&binary, &program, function, Some(&knowledge))
        .unwrap();

    // The merged variable has tokens with two different splits.
    let merged = (0..first.display.variables.len())
        .find(|&index| {
            let mut splits: Vec<_> = first
                .display
                .tokens
                .iter()
                .filter(|t| t.variable == Some(index))
                .filter_map(|t| t.split)
                .collect();
            splits.sort();
            splits.dedup();
            splits.len() >= 2
        })
        .expect("a merged variable");
    let selector = first.baseline.variables[merged].name.clone();
    let (knowledge, named) = request
        .rename_local(
            &binary,
            &program,
            &knowledge,
            LocalRename {
                baseline: &first.baseline,
                variable: &first.baseline.variables[merged],
                selector: &selector,
                name: "merged",
            },
        )
        .unwrap();
    let named = request
        .run_with_knowledge(&binary, &program, function, Some(&knowledge))
        .unwrap_or(named);
    let before = declared(&named.display);

    assert!(
        before.contains(&"merged".to_owned()),
        "{}",
        named.display.code
    );

    // Splits the value at the first `merged` token that has a split.
    let token = named
        .display
        .tokens
        .iter()
        .find(|t| &named.display.code[t.range.clone()] == "merged" && t.split.is_some())
        .unwrap();
    let split = token.split.unwrap();
    let at = token.address.unwrap();
    let (knowledge, output) = request
        .split_local(
            &binary,
            &program,
            &knowledge,
            LocalSplit {
                baseline: &named.baseline,
                split,
                at,
            },
        )
        .unwrap();

    assert_eq!(knowledge.local_splits(&location), vec![split]);

    // The split value either becomes a variable of its own or joins another variable that
    // the merge pass allows. Either way, only one declaration is named `merged`.
    let after = declared(&output.display);
    assert!(after.len() >= before.len(), "{}", output.display.code);
    assert_eq!(
        after.iter().filter(|name| *name == "merged").count(),
        1,
        "{}",
        output.display.code
    );
    assert!(
        stale(&output.display).is_empty(),
        "{:?}",
        output.display.warnings
    );

    // The variable that contains the split value gets a name of its own.
    let fields = fields::local_fields(&output.baseline).unwrap();
    let (index, piece) = output
        .baseline
        .variables
        .iter()
        .enumerate()
        .find(|(index, variable)| {
            variable.addresses.contains(&at)
                && !output.display.tokens.iter().any(|t| {
                    t.variable == Some(*index) && &output.display.code[t.range.clone()] == "merged"
                })
        })
        .expect("the split variable");
    let selector = fields
        .iter()
        .find(|field| field.variable == index)
        .unwrap()
        .selector
        .clone();
    let (knowledge, _) = request
        .rename_local(
            &binary,
            &program,
            &knowledge,
            LocalRename {
                baseline: &output.baseline,
                variable: piece,
                selector: &selector,
                name: "piece",
            },
        )
        .unwrap();
    let renamed = request
        .run_with_knowledge(&binary, &program, function, Some(&knowledge))
        .unwrap();
    let names = declared(&renamed.display);

    assert!(
        names.contains(&"piece".to_owned()) && names.contains(&"merged".to_owned()),
        "{}",
        renamed.display.code
    );
    assert!(
        stale(&renamed.display).is_empty(),
        "{:?}",
        renamed.display.warnings
    );

    // Undoing the rename and split restores the merged variable under its name.
    let knowledge = knowledge.undo(knowledge.revision()).unwrap();
    let knowledge = knowledge.undo(knowledge.revision()).unwrap();
    assert!(knowledge.local_splits(&location).is_empty());
    let restored = request
        .run_with_knowledge(&binary, &program, function, Some(&knowledge))
        .unwrap();

    assert_eq!(
        declared(&restored.display),
        before,
        "{}",
        restored.display.code
    );
    assert!(
        stale(&restored.display).is_empty(),
        "{:?}",
        restored.display.warnings
    );
}
