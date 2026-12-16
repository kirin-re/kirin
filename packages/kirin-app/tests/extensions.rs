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
    AnnotationKind, AppliesTo, Call, CallError, Invocation, InvocationSource, Permission,
    PreferenceValue, Return, Scope, Subject, annotations, functions, instructions, preferences,
    references, storage,
};
use std::{collections::BTreeMap, path::PathBuf, process::Command, sync::Arc};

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
        BTreeMap::new(),
        &folder,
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
                network: extensions::NetworkPolicy::DenyAll,
                filesystem: extensions::FilesystemPolicy::None,
                preferences: None,
                storage_folder: Some(&folder),
                dialogs: None,
                source: None,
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
    assert_eq!(extension.manifest.preferences.len(), 1);
    assert_eq!(extension.manifest.preferences[0].key, "comment-prefix");
    assert_eq!(extension.manifest.menu_items.len(), 3);
    assert_eq!(
        extension.manifest.menu_items[0].place,
        kirin_extension_protocol::MenuPlace::Extensions
    );

    // Fresh discovery bypasses the manifest cache cleanly (RFC 0010).
    let (fresh, fresh_broken) =
        extensions::discover_fresh(&host, &folder, &Cancellation::default());
    assert_eq!(fresh_broken.len(), 1);
    assert_eq!(fresh.len(), 1);
    assert_eq!(fresh[0].manifest, extension.manifest);

    let (cached, _) = extensions::discover(&host, &folder, &Cancellation::default());
    assert_eq!(cached.len(), 1);
    assert_eq!(cached[0].manifest, extension.manifest);

    let references = kirin_app::references::Index::new(&program);
    let first_fn = program
        .functions
        .iter()
        .find(|f| !references.incoming(f.start).is_empty())
        .unwrap_or_else(|| program.functions.iter().next().unwrap())
        .start;
    let second_fn = program
        .functions
        .iter()
        .find(|f| f.start != first_fn)
        .unwrap()
        .start;
    let knowledge = Knowledge::load_at(&program, None, fixture.0.join("sample.kirin")).unwrap();

    // Verify effective permission intersection (manifest ∩ granted), preferences resolution,
    // and storage service calls directly.
    let invalid_stored = BTreeMap::from([(
        "comment-prefix".to_owned(),
        serde_json::json!(42), // wrong type -> falls back to default
    )]);
    let resolved_default = extensions::preferences::resolve(
        &extension.manifest,
        Some(&invalid_stored),
        &extensions::FilesystemPolicy::None,
    );
    assert_eq!(
        resolved_default.get("comment-prefix"),
        Some(&PreferenceValue::Text("Called from".into()))
    );

    let mut session = Session::new(
        &program,
        &references,
        &knowledge,
        &extension.manifest.id,
        &[],
        &[Permission::EditProject],
        resolved_default,
        &folder,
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
    assert_eq!(
        session.answer(Call::Preferences(preferences::Call::Get(
            "comment-prefix".into()
        ))),
        Return::Preferences(preferences::Return::Value(Some(PreferenceValue::Text(
            "Called from".into()
        ))))
    );
    assert_eq!(
        session.answer(Call::Preferences(preferences::Call::Get("missing".into()))),
        Return::Preferences(preferences::Return::Value(None))
    );
    // Project storage requires EditProject; user storage does not.
    assert_eq!(
        session.answer(Call::Storage(storage::Call::Set {
            scope: Scope::Project,
            key: "k".into(),
            value: "v".into(),
        })),
        Return::Storage(storage::Return::Edited(Err(CallError::Denied(
            Permission::EditProject
        ))))
    );
    assert_eq!(
        session.answer(Call::Storage(storage::Call::Set {
            scope: Scope::User,
            key: "u".into(),
            value: "hello".into(),
        })),
        Return::Storage(storage::Return::Edited(Ok(())))
    );
    assert_eq!(
        session.answer(Call::Storage(storage::Call::Get {
            scope: Scope::User,
            key: "u".into(),
        })),
        Return::Storage(storage::Return::Value(Some("hello".into())))
    );
    assert_eq!(
        session.answer(Call::Storage(storage::Call::Keys {
            scope: Scope::User,
            prefix: "u".into(),
            after: String::new(),
            limit: 16,
        })),
        Return::Storage(storage::Return::Keys(vec!["u".into()]))
    );
    assert_eq!(
        session.answer(Call::Storage(storage::Call::Remove {
            scope: Scope::User,
            key: "u".into(),
        })),
        Return::Storage(storage::Return::Edited(Ok(())))
    );
    assert_eq!(
        session.answer(Call::Storage(storage::Call::Get {
            scope: Scope::User,
            key: "u".into(),
        })),
        Return::Storage(storage::Return::Value(None))
    );

    // Verify address-data distinguishes empty string from absent.
    let mut write_session = Session::new(
        &program,
        &references,
        &knowledge,
        &extension.manifest.id,
        &[Permission::EditProject],
        &[Permission::EditProject],
        BTreeMap::new(),
        &folder,
    );
    assert_eq!(
        write_session.answer(Call::Storage(storage::Call::SetAddressData {
            address: first_fn,
            key: "tag".into(),
            value: String::new(),
        })),
        Return::Storage(storage::Return::Edited(Ok(())))
    );
    assert_eq!(
        write_session.answer(Call::Storage(storage::Call::AddressData {
            address: first_fn,
            key: "tag".into(),
        })),
        Return::Storage(storage::Return::Value(Some(String::new())))
    );
    assert_eq!(
        write_session.answer(Call::Storage(storage::Call::AddressesWith {
            key: "tag".into(),
            start: 0,
            limit: 16,
        })),
        Return::Storage(storage::Return::Addresses(vec![first_fn]))
    );
    assert_eq!(
        write_session.answer(Call::Storage(storage::Call::RemoveAddressData {
            address: first_fn,
            key: "tag".into(),
        })),
        Return::Storage(storage::Return::Edited(Ok(())))
    );
    assert_eq!(
        write_session.answer(Call::Storage(storage::Call::AddressData {
            address: first_fn,
            key: "tag".into(),
        })),
        Return::Storage(storage::Return::Value(None))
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

    // Run 1: summary (starts lazy-resident host and writes user storage).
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
            network: extensions::NetworkPolicy::DenyAll,
            filesystem: extensions::FilesystemPolicy::None,
            preferences: None,
            storage_folder: Some(&folder),
            dialogs: None,
            source: None,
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
    assert!(extensions::user_storage_bytes(&folder, &extension.manifest.id) > 0);
    extensions::clear_user_storage(&folder, &extension.manifest.id).unwrap();
    assert_eq!(
        extensions::user_storage_bytes(&folder, &extension.manifest.id),
        0
    );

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
            network: extensions::NetworkPolicy::DenyAll,
            filesystem: extensions::FilesystemPolicy::None,
            preferences: None,
            storage_folder: Some(&folder),
            dialogs: None,
            source: None,
        },
        &Cancellation::default(),
        |_| {},
    );
    assert!(matches!(&denied, Err(RunError::Failed(t)) if t.contains("Denied")));

    // Run 3 on the same warm host with an overridden preference: succeeds, commits one undo step,
    // writes project storage + address data, and undoes comment + address data together.
    let custom_prefs = BTreeMap::from([(
        "comment-prefix".to_owned(),
        serde_json::json!("Invoked by:"),
    )]);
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
            network: extensions::NetworkPolicy::DenyAll,
            filesystem: extensions::FilesystemPolicy::None,
            preferences: Some(&custom_prefs),
            storage_folder: Some(&folder),
            dialogs: None,
            source: None,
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
    let comment = edited
        .value(&program.location(first_fn), Property::FunctionComment)
        .unwrap();
    assert!(
        comment.starts_with("Invoked by:") || comment == "No known callers.",
        "{comment}"
    );
    assert_eq!(
        edited.undo_label().as_deref(),
        Some("Comment on callers (Callers)")
    );
    assert!(
        edited
            .raw_value(
                &program.location(first_fn),
                "extension.example.callers.caller-count"
            )
            .is_some()
    );
    assert!(
        edited
            .extension_payload("extension.example.callers")
            .and_then(|v| v.get("last-commented"))
            .is_some()
    );
    let undone = edited.undo(edited.revision()).unwrap();
    assert_eq!(
        undone.value(&program.location(first_fn), Property::FunctionComment),
        None
    );
    assert_eq!(
        undone.raw_value(
            &program.location(first_fn),
            "extension.example.callers.caller-count"
        ),
        None
    );

    // Run 4 (RFC 0007): non-blocking snapshot execution + disjoint concurrent user edit merges
    // cleanly while conflicting concurrent user edit is rejected.
    let base = undone;
    let staged_disjoint = extensions::run_on_snapshot(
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
            knowledge: &base,
            granted: &[Permission::EditProject],
            network: extensions::NetworkPolicy::DenyAll,
            filesystem: extensions::FilesystemPolicy::None,
            preferences: None,
            storage_folder: Some(&folder),
            dialogs: None,
            source: None,
        },
        &Cancellation::default(),
        |_| {},
    )
    .unwrap();

    // User edits a disjoint function while the extension was running.
    let concurrent_disjoint = base
        .edit(
            base.revision(),
            &program,
            program.location(second_fn),
            Property::FunctionComment,
            "User concurrent note".into(),
        )
        .unwrap();
    assert_ne!(concurrent_disjoint.revision(), base.revision());

    let merged = extensions::commit_staged(&concurrent_disjoint, staged_disjoint)
        .unwrap()
        .knowledge
        .expect("expected merged knowledge");
    assert_eq!(
        merged.value(&program.location(second_fn), Property::FunctionComment),
        Some("User concurrent note")
    );
    assert!(
        merged
            .value(&program.location(first_fn), Property::FunctionComment)
            .is_some()
    );

    // Now stage a run on `base_conflict`, then have the user edit the SAME assertion.
    let base_conflict = merged.undo(merged.revision()).unwrap();
    let staged_conflict = extensions::run_on_snapshot(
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
            knowledge: &base_conflict,
            granted: &[Permission::EditProject],
            network: extensions::NetworkPolicy::DenyAll,
            filesystem: extensions::FilesystemPolicy::None,
            preferences: None,
            storage_folder: Some(&folder),
            dialogs: None,
            source: None,
        },
        &Cancellation::default(),
        |_| {},
    )
    .unwrap();

    let concurrent_conflict = base_conflict
        .edit(
            base_conflict.revision(),
            &program,
            program.location(first_fn),
            Property::FunctionComment,
            "User edited same comment".into(),
        )
        .unwrap();

    let conflict_err = extensions::commit_staged(&concurrent_conflict, staged_conflict);
    assert!(
        matches!(conflict_err, Err(RunError::Failed(_))),
        "expected conflict error, got {:?}",
        conflict_err.map(|_| "Ok")
    );
    assert_eq!(
        concurrent_conflict.value(&program.location(first_fn), Property::FunctionComment),
        Some("User edited same comment")
    );

    host.stop_all();
}
