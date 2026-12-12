//! Call signature tests.
//!
//! These tests cover call signatures, which Ghidra calls "Override Signature". A call signature is
//! the prototype that one call is decompiled with. The test gives a variadic call its prototype so
//! that its format argument gets a type.

#![cfg(all(target_os = "linux", target_arch = "x86_64"))]
use kirin_analysis::{Cancellation, Engine};
use kirin_app::{decompile::DecompileRequest, knowledge::Knowledge, types::c};
use kirin_core::types::{Provenance, Signature, TypeKind};
use std::{path::PathBuf, process::Command};

struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn signature(
    text: &str,
    knowledge: &Knowledge,
    program: &kirin_core::program::Program,
) -> Signature {
    let parsed = c::parse(
        &format!("{text};"),
        &knowledge.types(program),
        program.layout,
        Provenance::User,
    )
    .unwrap_or_else(|e| panic!("{text}: {}", e.message));
    parsed
        .types
        .into_iter()
        .find_map(|(_, def)| match def.kind {
            TypeKind::Function(signature) => Some(signature),
            _ => None,
        })
        .unwrap()
}

#[test]
#[ignore = "requires kirin-engine and an x86-64 C toolchain"]
fn a_call_signature_types_one_call() {
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "kirin-call-signatures-{}",
        kirin_app::scratch::unique()
    )));
    std::fs::create_dir(&fixture.0).unwrap();
    let source = fixture.0.join("fixture.c");
    let binary = fixture.0.join("fixture.so");

    std::fs::write(
        &source,
        "extern int logf_(const char *fmt, ...);\n\
         typedef long (*handler)(void *);\n\
         long dispatch(handler *table, int i, void *arg) { return table[i](arg); }\n\
         int report(int a, int b) { return logf_(\"x\", a, b); }\n",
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
    let start = |name: &str| {
        program
            .functions
            .iter()
            .find(|f| f.name == name)
            .unwrap()
            .start
    };
    let knowledge =
        Knowledge::load_at(&program, Some(&binary), fixture.0.join("project.kirin")).unwrap();
    let request = DecompileRequest::default();
    let decompile = |knowledge: &Knowledge, name: &str| {
        request
            .run_with_knowledge(&binary, &program, start(name), Some(knowledge))
            .unwrap()
            .display
    };
    let before = decompile(&knowledge, "report");
    let call = before
        .tokens
        .iter()
        .find(|t| &before.code[t.range.clone()] == "logf_")
        .and_then(|t| t.call.clone())
        .unwrap_or_else(|| panic!("no call in {}", before.code));

    // The prototypes the decompiler prints for a direct and an indirect call must parse as C.
    signature(&call.prototype, &knowledge, &program);
    let indirect = decompile(&knowledge, "dispatch");
    let pointer = indirect.tokens.iter().find_map(|t| t.call.clone()).unwrap();
    signature(&pointer.prototype, &knowledge, &program);

    // With the variadic prototype, the format argument gets its type.
    let typed = signature("int logf_(char *fmt, ...)", &knowledge, &program);
    let knowledge = knowledge
        .edit_call_signature(
            knowledge.revision(),
            &program,
            start("report"),
            call.address,
            Some(&typed),
        )
        .unwrap();
    let after = decompile(&knowledge, "report");
    assert!(after.code.contains("logf_(\"x\",a,b)"), "{}", after.code);
    assert!(after.warnings.is_empty(), "{:?}", after.warnings);
    let reported = after.tokens.iter().find_map(|t| t.call.clone()).unwrap();
    assert_eq!(reported.prototype, "int logf_(char *fmt, ...)");

    // Undoing the edit hides the format string again.
    let undone = knowledge.undo(knowledge.revision()).unwrap();
    assert!(!decompile(&undone, "report").code.contains("\"x\""));
}
