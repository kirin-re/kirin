//! Tests of extensions run through the extension host on a real program.
//!
//! The tests build the example extension of `kirin-extension-api` for `wasm32-wasip2` and run it
//! with the host that `KIRIN_EXTENSION_HOST` names. They are ignored by default because they need
//! the host, `kirin-engine`, the WebAssembly target, and a C toolchain.
#![cfg(all(target_os = "linux", target_arch = "x86_64"))]
use kirin_analysis::{Cancellation, extension::Host};
use kirin_app::{
    analysis::decode::background::BackgroundAnalysis,
    extensions::{self, Extension, Ran, Run, RunError, Session},
    knowledge::{Knowledge, Property},
};
use kirin_core::program::Program;
use kirin_extension_protocol::{
    AnnotationKind, AppliesTo, Call, CallError, Invocation, InvocationSource, Permission, Return,
    Subject, annotations, functions, instructions, references,
};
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
    assert_eq!(extension.sha256.len(), 64);
    assert_eq!(manifest.permissions, [Permission::EditProject]);
    let command = |id: &str| manifest.commands.iter().find(|c| c.id == id).unwrap();
    assert_eq!(command("summary").applies_to, AppliesTo::Program);
    assert_eq!(command("comment-callers").applies_to, AppliesTo::Function);

    // Second discovery reuses the manifest cache cleanly.
    let (cached_found, cached_broken) =
        extensions::discover(&host, &folder, &Cancellation::default());
    assert_eq!(cached_broken.len(), 1);
    assert_eq!(cached_found.len(), 1);
    assert_eq!(cached_found[0].manifest, extension.manifest);

    let helper = program
        .functions
        .iter()
        .find(|function| function.name == "helper")
        .unwrap()
        .start;
    let references = kirin_app::references::Index::new(&program);
    let knowledge = Knowledge::load_at(&program, Some(&binary), fixture.0.join("p.kirin")).unwrap();

    // Verify new service calls directly: function-blocks, function-instructions, paged
    // references-to, and effective permission intersection.
    let mut session = Session::new(
        &program,
        &references,
        &knowledge,
        &manifest.id,
        &[],
        &[Permission::EditProject],
    );
    // Granted in preferences but omitted from manifest => denied.
    assert_eq!(
        session.answer(Call::Annotations(annotations::Call::SetAnnotation {
            address: helper,
            kind: AnnotationKind::Comment,
            value: "blocked".into(),
        })),
        Return::Annotations(annotations::Return::Edited(Err(CallError::Denied(
            Permission::EditProject
        ))))
    );
    let Return::Functions(functions::Return::Blocks(blocks)) =
        session.answer(Call::Functions(functions::Call::FunctionBlocks(helper)))
    else {
        panic!("expected Blocks");
    };
    assert!(!blocks.is_empty());
    let Return::Instructions(instructions::Return::Instructions(insns)) = session.answer(
        Call::Instructions(instructions::Call::FunctionInstructions {
            entry: helper,
            start: 0,
            limit: 64,
        }),
    ) else {
        panic!("expected Instructions");
    };
    assert!(!insns.is_empty());
    let Return::References(references::Return::References(first_ref)) =
        session.answer(Call::References(references::Call::ReferencesTo {
            target: helper,
            start: 0,
            limit: 1,
        }))
    else {
        panic!("expected References");
    };
    assert_eq!(first_ref.len(), 1);
    let Return::References(references::Return::References(next_refs)) =
        session.answer(Call::References(references::Call::ReferencesTo {
            target: helper,
            start: first_ref[0].source + 1,
            limit: 16,
        }))
    else {
        panic!("expected References");
    };
    assert!(!next_refs.is_empty());

    let run = |id: &str, granted: &[Permission]| {
        let mut reports = Vec::new();
        let result = extensions::run(
            &host,
            Run {
                extension: &extension,
                command: command(id),
                invocation: Invocation {
                    subject: Subject::Address(helper),
                    source: InvocationSource::Palette,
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
    // This also exercises reusing the warm lazy-resident host process across multiple runs.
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

    host.stop_all();
}

#[test]
#[ignore = "requires kirin-extension-host (KIRIN_EXTENSION_HOST) and wasm32-wasip2"]
fn lazy_resident_host_and_sections_on_sample_program() {
    let host = Host::new(std::env::var_os("KIRIN_EXTENSION_HOST").expect("KIRIN_EXTENSION_HOST"));
    let fixture = Fixture(
        std::env::temp_dir().join(format!("kirin-ext-sample-{}", kirin_app::scratch::unique())),
    );
    std::fs::create_dir(&fixture.0).unwrap();
    let component = example();
    let program = kirin_core::program::sample();

    let folder = fixture.0.join("extensions");
    std::fs::create_dir(&folder).unwrap();
    std::fs::copy(&component, folder.join("callers.wasm")).unwrap();
    std::fs::write(folder.join("broken.wasm"), b"not a component").unwrap();

    // First discovery populates the manifest cache; second reuses it.
    let (found, broken) = extensions::discover(&host, &folder, &Cancellation::default());
    assert_eq!(broken.len(), 1, "{broken:?}");
    let [extension]: [Extension; 1] = found.try_into().unwrap();
    assert_eq!(extension.manifest.id, "example.callers");
    assert_eq!(extension.sha256.len(), 64);

    let (cached, _) = extensions::discover(&host, &folder, &Cancellation::default());
    assert_eq!(cached.len(), 1);
    assert_eq!(cached[0].manifest, extension.manifest);

    let first_fn = program.functions.iter().next().unwrap().start;
    let references = kirin_app::references::Index::new(&program);
    let knowledge = Knowledge::load_at(&program, None, fixture.0.join("sample.kirin")).unwrap();

    // Verify effective permission intersection (manifest ∩ granted).
    let mut session = Session::new(
        &program,
        &references,
        &knowledge,
        &extension.manifest.id,
        &[],
        &[Permission::EditProject],
    );
    assert_eq!(
        session.answer(Call::Annotations(annotations::Call::SetAnnotation {
            address: first_fn,
            kind: AnnotationKind::Comment,
            value: "denied".into(),
        })),
        Return::Annotations(annotations::Return::Edited(Err(CallError::Denied(
            Permission::EditProject
        ))))
    );

    // Verify function-blocks and function-instructions.
    let Return::Functions(functions::Return::Blocks(blocks)) =
        session.answer(Call::Functions(functions::Call::FunctionBlocks(first_fn)))
    else {
        panic!("expected Blocks");
    };
    assert!(!blocks.is_empty());

    let Return::Instructions(instructions::Return::Instructions(insns)) = session.answer(
        Call::Instructions(instructions::Call::FunctionInstructions {
            entry: first_fn,
            start: 0,
            limit: 64,
        }),
    ) else {
        panic!("expected Instructions");
    };
    assert!(!insns.is_empty());

    let command = |id: &str| {
        extension
            .manifest
            .commands
            .iter()
            .find(|c| c.id == id)
            .unwrap()
    };

    // Run 1: summary (starts lazy-resident host).
    let mut reports = Vec::new();
    let summary = extensions::run(
        &host,
        Run {
            extension: &extension,
            command: command("summary"),
            invocation: Invocation {
                subject: Subject::Address(first_fn),
                source: InvocationSource::Palette,
            },
            program: &program,
            references: &references,
            knowledge: &knowledge,
            granted: &[],
        },
        &Cancellation::default(),
        |report| reports.push(report),
    );
    let Ok(Ran {
        message: Some(message),
        knowledge: None,
    }) = summary
    else {
        panic!("{:?}", summary.err());
    };
    assert!(message.contains("functions"), "{message}");
    assert!(!reports.is_empty());

    // Run 2 on the same warm host: denied without permission.
    let denied = extensions::run(
        &host,
        Run {
            extension: &extension,
            command: command("comment-callers"),
            invocation: Invocation {
                subject: Subject::Address(first_fn),
                source: InvocationSource::Palette,
            },
            program: &program,
            references: &references,
            knowledge: &knowledge,
            granted: &[],
        },
        &Cancellation::default(),
        |_| {},
    );
    assert!(matches!(&denied, Err(RunError::Failed(t)) if t.contains("Denied")));

    // Run 3 on the same warm host: succeeds with permission and commits one undo step.
    let ok = extensions::run(
        &host,
        Run {
            extension: &extension,
            command: command("comment-callers"),
            invocation: Invocation {
                subject: Subject::Address(first_fn),
                source: InvocationSource::Palette,
            },
            program: &program,
            references: &references,
            knowledge: &knowledge,
            granted: &[Permission::EditProject],
        },
        &Cancellation::default(),
        |_| {},
    );
    let edited = match ok {
        Ok(Ran {
            knowledge: Some(edited),
            ..
        }) => edited,
        other => panic!("{:?}", other.err()),
    };
    assert!(
        edited
            .value(&program.location(first_fn), Property::FunctionComment)
            .is_some()
    );
    assert_eq!(
        edited.undo_label().as_deref(),
        Some("Comment on callers (Callers)")
    );
    let undone = edited.undo(edited.revision()).unwrap();
    assert_eq!(
        undone.value(&program.location(first_fn), Property::FunctionComment),
        None
    );

    host.stop_all();
}
