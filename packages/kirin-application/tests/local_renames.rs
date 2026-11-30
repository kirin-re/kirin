//! Regression coverage for engine alias collisions and variable identity after naming.
#![cfg(all(target_os = "linux", target_arch = "x86_64"))]
use kirin_application::{
    decompile::{DecompileRequest, LocalRename, fields},
    knowledge::Knowledge,
};
use kirin_kuna::{Cancellation, Kuna};
use kirin_project::{Assertion, AssertionKey, Change, Origin, Store, Transaction};
use std::{path::PathBuf, process::Command};

struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
#[ignore = "requires pinned Kuna and an x86-64 C toolchain"]
fn argument_collisions_are_rejected_and_legacy_duplicates_can_be_repaired() {
    let fixture = Fixture(std::env::temp_dir().join(format!(
            "kirin-local-renames-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        )));
    std::fs::create_dir(&fixture.0).unwrap();
    let source = fixture.0.join("fixture.c");
    let binary = fixture.0.join("fixture");
    std::fs::write(&source, "__attribute__((noinline)) long combine(long left,long right) { long sum=left+right; long scaled=sum*3; return scaled+left; } int main(void) { return combine(4,7); }").unwrap();
    assert!(
        Command::new("cc")
            .args(["-O0", "-fno-pie", "-no-pie", "-Wl,--build-id=none"])
            .arg(&source)
            .arg("-o")
            .arg(&binary)
            .status()
            .unwrap()
            .success()
    );
    let program = Kuna::discover()
        .analyze(&binary, &Cancellation::default())
        .unwrap()
        .program;
    let function = program
        .functions
        .iter()
        .find(|function| function.name == "combine")
        .unwrap();
    let request = DecompileRequest::default();
    let baseline = request.run(&binary, &program, function.start).unwrap();
    let first = baseline
        .variables
        .iter()
        .find(|variable| variable.arg_index == Some(0))
        .unwrap();
    let second = baseline
        .variables
        .iter()
        .find(|variable| variable.arg_index == Some(1))
        .unwrap();
    let path = fixture.0.join("project.kirin");
    let knowledge = Knowledge::load_at(&program, Some(&binary), path.clone()).unwrap();
    let rejected = request.rename_local(
        &binary,
        &program,
        &knowledge,
        LocalRename {
            baseline: &baseline,
            variable: first,
            selector: "a0",
            name: "a1",
        },
    );
    assert!(rejected.err().unwrap().contains("already used"));
    assert_eq!(
        Knowledge::load_at(&program, Some(&binary), path.clone())
            .unwrap()
            .revision(),
        0
    );
    let (knowledge, _) = request
        .rename_local(
            &binary,
            &program,
            &knowledge,
            LocalRename {
                baseline: &baseline,
                variable: first,
                selector: "a0",
                name: "left",
            },
        )
        .unwrap();
    assert!(
        request
            .rename_local(
                &binary,
                &program,
                &knowledge,
                LocalRename {
                    baseline: &baseline,
                    variable: second,
                    selector: "a1",
                    name: "left"
                }
            )
            .is_err()
    );
    assert_eq!(
        Knowledge::load_at(&program, Some(&binary), path.clone())
            .unwrap()
            .revision(),
        1
    );

    // Simulate a record produced before collision validation existed. The engine
    // accepts it and prints duplicate arguments; their declaration indices remain distinct.
    let legacy_path = fixture.0.join("legacy.kirin");
    Knowledge::load_at(&program, Some(&binary), legacy_path.clone()).unwrap();
    let mut evidence = first.clone();
    evidence.line_numbers.clear();
    evidence.addresses.sort_unstable();
    evidence.addresses.dedup();
    Store::open(&legacy_path).unwrap().commit(0, Transaction { label: "Legacy duplicate argument".into(), changes: vec![Change { key: AssertionKey { location: baseline.function.clone(), property: "annotation.local-name.a0".into() }, before: None, after: Some(Assertion { origin: Origin::User, value: serde_json::json!({"version": 1, "engine": kirin_kuna::TESTED_VERSION, "selector": "a0", "name": "a1", "evidence": evidence}).to_string() }) }] }).unwrap();
    let legacy = Knowledge::load_at(&program, Some(&binary), legacy_path.clone()).unwrap();
    let output = request
        .run_with_knowledge(&binary, &program, function.start, Some(&legacy))
        .unwrap();
    assert!(
        output.display.code.contains("long a1,long a1"),
        "{}",
        output.display.code
    );
    let fields = fields::local_fields(&output.display).unwrap();
    assert_eq!(
        fields.len(),
        fields::local_fields(&output.baseline).unwrap().len(),
        "retained identities preserve uses even when legacy labels have identical spelling"
    );
    let originals: Vec<_> = fields
        .iter()
        .map(|field| fields::original_local(&output.baseline, &output.display, field).unwrap())
        .collect();
    assert_eq!(originals[0].1, "a0");
    assert_eq!(originals[1].1, "a1");
    let (repaired, output) = request
        .rename_local(
            &binary,
            &program,
            &legacy,
            LocalRename {
                baseline: &baseline,
                variable: &originals[1].0,
                selector: &originals[1].1,
                name: "right",
            },
        )
        .unwrap();
    assert!(
        output.display.code.contains("long a1,long right"),
        "{}",
        output.display.code
    );
    assert!(fields::local_fields(&output.display).unwrap().len() > 2);
    let reopened = Knowledge::load_at(&program, Some(&binary), legacy_path).unwrap();
    let output = request
        .run_with_knowledge(&binary, &program, function.start, Some(&reopened))
        .unwrap();
    assert!(output.display.code.contains("long a1,long right"));
    let (repaired, output) = request
        .rename_local(
            &binary,
            &program,
            &repaired,
            LocalRename {
                baseline: &baseline,
                variable: first,
                selector: "a0",
                name: "left",
            },
        )
        .unwrap();
    assert!(output.display.code.contains("long left,long right"));
    let undone = repaired.undo(repaired.revision()).unwrap();
    let output = request
        .run_with_knowledge(&binary, &program, function.start, Some(&undone))
        .unwrap();
    assert!(output.display.code.contains("long a1,long right"));
}
