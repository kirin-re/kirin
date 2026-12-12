//! Union field tests.
//!
//! These tests force a union field where code reads the union (Ghidra's "Force Union Field").
//!
//! The decompiler reads the union through the chosen field. Choosing Automatic lets the decompiler
//! pick the field again. Undoing restores the forced field.
#![cfg(all(target_os = "linux", target_arch = "x86_64"))]
use kirin_analysis::{Cancellation, Engine};
use kirin_app::{
    decompile::{DecompileRequest, UnionFieldEdit},
    knowledge::Knowledge,
};
use std::{path::PathBuf, process::Command};

struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
#[ignore = "requires kirin-engine and an x86-64 C toolchain"]
fn a_forced_union_field_is_read_until_automatic_or_undo() {
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "kirin-union-fields-{}",
        kirin_app::scratch::unique()
    )));
    std::fs::create_dir(&fixture.0).unwrap();
    let source = fixture.0.join("fixture.c");
    let binary = fixture.0.join("fixture.so");

    // `put` stores through `.u`. Before any field is forced, the decompiler prints that store
    // through `.i`.
    std::fs::write(
        &source,
        "union val { int i; float f; unsigned int u; };\n\
         struct box { int tag; union val v; };\n\
         void put(struct box *b, int x) { b->v.u = x; b->tag = 1; }\n",
    )
    .unwrap();

    assert!(
        Command::new("cc")
            .args(["-O1", "-g", "-shared", "-fPIC", "-Wl,--build-id=none"])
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
        .find(|function| function.name == "put")
        .unwrap()
        .start;
    let location = program.location(function);
    let knowledge =
        Knowledge::load_at(&program, Some(&binary), fixture.0.join("project.kirin")).unwrap();
    let request = DecompileRequest::default();
    let first = request
        .run_with_knowledge(&binary, &program, function, Some(&knowledge))
        .unwrap();

    assert!(
        first.display.code.contains(".i = x;"),
        "{}",
        first.display.code
    );

    let edge = first
        .display
        .tokens
        .iter()
        .find(|t| &first.display.code[t.range.clone()] == "i")
        .and_then(|t| t.union_edge.clone())
        .expect("a union edge on `.i`");
    assert_eq!(edge.fields, ["i", "f", "u"]);
    let force = |knowledge: &Knowledge, field| {
        request
            .force_union_field(
                &binary,
                &program,
                knowledge,
                UnionFieldEdit {
                    baseline: &first.baseline,
                    edge: &edge,
                    field,
                },
            )
            .unwrap()
    };
    let (forced, output) = force(&knowledge, Some(2));

    assert_eq!(forced.union_fields(&location), vec![edge.force(2)]);
    assert!(
        output.display.code.contains(".u = x;"),
        "{}",
        output.display.code
    );
    assert!(
        output.display.warnings.iter().all(|w| !w.contains("union")),
        "{:?}",
        output.display.warnings
    );

    // Choosing Automatic lets the decompiler pick the field again.
    let (automatic, output) = force(&forced, None);
    assert!(automatic.union_fields(&location).is_empty());
    assert!(
        output.display.code.contains(".i = x;"),
        "{}",
        output.display.code
    );

    // Undoing restores the forced field.
    let undone = automatic.undo(automatic.revision()).unwrap();
    assert_eq!(undone.union_fields(&location), vec![edge.force(2)]);
    let output = request
        .run_with_knowledge(&binary, &program, function, Some(&undone))
        .unwrap();

    assert!(
        output.display.code.contains(".u = x;"),
        "{}",
        output.display.code
    );
}
