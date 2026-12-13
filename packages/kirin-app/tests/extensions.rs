//! Tests of extensions run through the extension host on a real program.
//!
//! The tests build the example extension of `kirin-extension-api` for `wasm32-wasip2` and run it
//! with the host that `KIRIN_EXTENSION_HOST` names. They are ignored by default because they need
//! the host, `kirin-engine`, the WebAssembly target, and a C toolchain.
#![cfg(all(target_os = "linux", target_arch = "x86_64"))]
use kirin_analysis::{Cancellation, extension::Host};
use kirin_app::{
    analysis::decode::background::BackgroundAnalysis,
    extensions::{self, Extension, Ran, Run, RunError},
    knowledge::{Knowledge, Property},
};
use kirin_core::program::Program;
use kirin_extension_protocol::{Invocation, Permission};
use std::{path::PathBuf, process::Command, sync::Arc};

struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

// Builds the example extension and returns the path of its component.
fn example() -> PathBuf {
    let target = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("extensions");
    let status = Command::new(env!("CARGO"))
        .args([
            "build",
            "-p",
            "kirin-extension-api",
            "--example",
            "callers",
            "--target",
            "wasm32-wasip2",
            "--target-dir",
        ])
        .arg(&target)
        .status()
        .unwrap();
    assert!(status.success());
    target.join("wasm32-wasip2/debug/examples/callers.wasm")
}

// Compiles a program in which `helper` is called from `twice` and `main`, and analyzes it until
// the reference walk is complete.
fn program(fixture: &Fixture) -> (PathBuf, Arc<Program>) {
    let source = fixture.0.join("fixture.c");
    let binary = fixture.0.join("fixture");
    std::fs::write(
        &source,
        "__attribute__((noinline)) int helper(int x) { return x * 3 + 1; }\n\
         __attribute__((noinline)) int twice(int x) { return helper(helper(x)); }\n\
         int main(int argc, char **argv) { return helper(argc) + twice(argc); }\n",
    )
    .unwrap();
    assert!(
        Command::new("cc")
            .args(["-O1", "-Wl,--build-id=none"])
            .arg(&source)
            .arg("-o")
            .arg(&binary)
            .status()
            .unwrap()
            .success()
    );
    let opened = kirin_analysis::Engine::discover()
        .analyze_with(&binary, None, &Default::default(), &Default::default())
        .unwrap();
    let analysis = BackgroundAnalysis::default();
    let mut program = Arc::new(opened.program);
    let started = std::time::Instant::now();
    while !analysis.idle() {
        let batch = analysis
            .run_batch(
                &binary,
                &program,
                &[],
                &Default::default(),
                &Default::default(),
            )
            .unwrap();
        if let Some(view) = batch.view {
            program = view.program;
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(60));
    }
    assert!(program.references.is_complete());
    (binary, program)
}

#[test]
#[ignore = "requires kirin-extension-host (KIRIN_EXTENSION_HOST), kirin-engine, wasm32-wasip2, and cc"]
fn an_extension_reads_the_program_and_edits_it_in_one_undo_step() {
    let host = Host::new(std::env::var_os("KIRIN_EXTENSION_HOST").expect("KIRIN_EXTENSION_HOST"));
    let fixture = Fixture(
        std::env::temp_dir().join(format!("kirin-extensions-{}", kirin_app::scratch::unique())),
    );
    std::fs::create_dir(&fixture.0).unwrap();
    let component = example();
    let (binary, program) = program(&fixture);

    // Discovery reads the manifest from the component in the extensions folder.
    let folder = fixture.0.join("extensions");
    std::fs::create_dir(&folder).unwrap();
    std::fs::copy(&component, folder.join("callers.wasm")).unwrap();
    std::fs::write(folder.join("broken.wasm"), b"not a component").unwrap();
    let (found, broken) = extensions::discover(&host, &folder, &Cancellation::default());
    assert_eq!(broken.len(), 1, "{broken:?}");
    let [extension]: [Extension; 1] = found.try_into().unwrap();
    let manifest = &extension.manifest;
    assert_eq!(
        (manifest.id.as_str(), manifest.api.as_str()),
        ("example.callers", "0.1.0")
    );
    assert_eq!(manifest.permissions, [Permission::EditProject]);
    let command = |id: &str| manifest.commands.iter().find(|c| c.id == id).unwrap();

    let helper = program
        .functions
        .iter()
        .find(|function| function.name == "helper")
        .unwrap()
        .start;
    let references = kirin_app::references::Index::new(&program);
    let knowledge = Knowledge::load_at(&program, Some(&binary), fixture.0.join("p.kirin")).unwrap();
    let run = |id: &str, granted: &[Permission]| {
        let mut reports = Vec::new();
        let result = extensions::run(
            &host,
            Run {
                extension: &extension,
                command: command(id),
                invocation: Invocation {
                    address: helper,
                    selection: Vec::new(),
                },
                program: &program,
                references: &references,
                knowledge: &knowledge,
                granted,
            },
            &Cancellation::default(),
            |report| reports.push(report),
        );
        (result, reports)
    };

    // A command that only reads needs no permission and pages through every function.
    let (summary, reports) = run("summary", &[]);
    let Ok(Ran {
        message: Some(message),
        knowledge: None,
    }) = summary
    else {
        panic!("{:?}", summary.err());
    };
    let functions = program.functions.iter().count();
    assert!(
        message.contains(&format!("{functions} functions")),
        "{message}"
    );
    assert!(!reports.is_empty());

    // An edit without the permission is denied, and the command reports the denial.
    let (denied, _) = run("comment-callers", &[]);
    assert!(
        matches!(&denied, Err(RunError::Failed(text)) if text.contains("Denied")),
        "{:?}",
        denied.err()
    );

    // With the permission, the edit is committed as one undo step labelled with the command.
    let (commented, _) = run("comment-callers", &[Permission::EditProject]);
    let edited = match commented {
        Ok(Ran {
            knowledge: Some(edited),
            ..
        }) => edited,
        other => panic!("{:?}", other.err()),
    };
    assert_eq!(
        edited.value(&program.location(helper), Property::FunctionComment),
        Some("Called from main, twice.")
    );
    assert_eq!(
        edited.undo_label().as_deref(),
        Some("Comment on callers (Callers)")
    );
    let undone = edited.undo(edited.revision()).unwrap();
    assert_eq!(
        undone.value(&program.location(helper), Property::FunctionComment),
        None
    );
}
