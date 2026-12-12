//! Tests of incoming references against the engine.
//!
//! Incoming references come from the reference walk, which background analysis runs beside
//! decoding. The calls that the walk finds must match the ones that `kuna xrefs` reports.
#![cfg(all(target_os = "linux", target_arch = "x86_64"))]
use kirin_app::analysis::decode::background::BackgroundAnalysis;
use kirin_core::program::ReferenceKind;
use std::{collections::BTreeSet, path::PathBuf, process::Command};

struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
#[ignore = "requires kirin-engine (KIRIN_ENGINE) and an x86-64 C toolchain"]
fn background_analysis_indexes_the_calls_that_kuna_xrefs_reports() {
    let engine = PathBuf::from(std::env::var_os("KIRIN_ENGINE").expect("KIRIN_ENGINE"));
    let fixture = Fixture(
        std::env::temp_dir().join(format!("kirin-references-{}", kirin_app::scratch::unique())),
    );
    std::fs::create_dir(&fixture.0).unwrap();
    let source = fixture.0.join("fixture.c");
    let binary = fixture.0.join("fixture");

    // `helper` is called from `twice` and from `main`. `main` also stores its address in `slot`.
    std::fs::write(
        &source,
        "__attribute__((noinline)) int helper(int x) { return x * 3 + 1; }\n\
         __attribute__((noinline)) int twice(int x) { return helper(helper(x)); }\n\
         int (*volatile slot)(int);\n\
         int main(int argc, char **argv) { slot = helper; return helper(argc) + twice(argc); }\n",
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
    let mut program = std::sync::Arc::new(opened.program);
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
        assert!(
            batch
                .notes
                .iter()
                .all(|note| !matches!(note, kirin_core::note::Note::ReferencesUnavailable { .. })),
            "{:?}",
            batch.notes
        );
        if let Some(view) = batch.view {
            program = view.program;
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(60));
    }
    assert!(program.references.is_complete());

    let helper = program
        .functions
        .iter()
        .find(|function| function.name == "helper")
        .unwrap()
        .start;
    let index = kirin_app::references::Index::new(&program);
    let calls: BTreeSet<u64> = index
        .incoming(helper)
        .iter()
        .filter(|reference| reference.kind == ReferenceKind::Call)
        .map(|reference| reference.source)
        .collect();
    assert_eq!(calls.len(), 3, "{calls:x?}");
    assert!(
        index
            .incoming(helper)
            .iter()
            .any(|reference| reference.kind == ReferenceKind::Address)
    );

    // Runs the engine's `xrefs` command to list the same calls.
    let output = Command::new(&engine)
        .arg("xrefs")
        .arg(&binary)
        .args(["--to", "helper", "--kind", "call", "--json"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let kuna: BTreeSet<u64> = json["xrefs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["address"].as_u64().unwrap())
        .collect();
    assert_eq!(calls, kuna);
}

#[test]
#[ignore = "requires kirin-engine and an x86-64 C toolchain with binutils"]
fn the_walk_starts_again_from_functions_the_user_creates() {
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "kirin-references-created-{}",
        kirin_app::scratch::unique()
    )));
    std::fs::create_dir(&fixture.0).unwrap();
    let source = fixture.0.join("fixture.c");
    let binary = fixture.0.join("fixture");

    // The binary is stripped and has no unwind tables, so the walk does not reach `orphan` on its
    // own. `orphan` is in a section of its own, behind 13 bytes of padding.
    std::fs::write(
        &source,
        "__attribute__((noinline)) int helper(int x) { return x * 3 + 1; }\n\
         __asm__(\".section .orphan,\\\"ax\\\",@progbits\\n.fill 13,1,0xff\\n.previous\");\n\
         __attribute__((noinline, used, section(\".orphan\"))) static int orphan(int x) \
         { return helper(x) + 7; }\n\
         int main(int argc, char **argv) { return helper(argc); }\n",
    )
    .unwrap();
    assert!(
        Command::new("cc")
            .args([
                "-O1",
                "-fno-asynchronous-unwind-tables",
                "-fno-unwind-tables",
                "-Wl,--build-id=none",
            ])
            .arg(&source)
            .arg("-o")
            .arg(&binary)
            .status()
            .unwrap()
            .success()
    );
    let symbols = Command::new("nm").arg(&binary).output().unwrap();
    let address = |name: &str| {
        String::from_utf8_lossy(&symbols.stdout)
            .lines()
            .find(|line| line.ends_with(&format!(" {name}")))
            .and_then(|line| u64::from_str_radix(line.split(' ').next().unwrap(), 16).ok())
            .unwrap()
    };
    let (helper, orphan) = (address("helper"), address("orphan"));
    assert!(
        Command::new("strip")
            .arg(&binary)
            .status()
            .unwrap()
            .success()
    );

    let opened = kirin_analysis::Engine::discover()
        .analyze_with(&binary, None, &Default::default(), &Default::default())
        .unwrap();
    let analysis = BackgroundAnalysis::default();
    let mut program = std::sync::Arc::new(opened.program);
    let mut run = |created: &BTreeSet<u64>| {
        let started = std::time::Instant::now();
        loop {
            let batch = analysis
                .run_batch(&binary, &program, &[], &Default::default(), created)
                .unwrap();
            if let Some(view) = batch.view {
                program = view.program;
            }
            if analysis.idle() {
                break;
            }
            assert!(started.elapsed() < std::time::Duration::from_secs(60));
        }
        assert!(program.references.is_complete());
        let index = kirin_app::references::Index::new(&program);
        index
            .incoming(helper)
            .iter()
            .filter(|reference| reference.kind == ReferenceKind::Call)
            .map(|reference| reference.source)
            .collect::<Vec<_>>()
    };

    assert_eq!(run(&BTreeSet::new()).len(), 1);
    let calls = run(&BTreeSet::from([orphan]));
    assert_eq!(calls.len(), 2, "{calls:x?}");
    assert!(
        calls
            .iter()
            .any(|&source| source >= orphan && source < orphan + 16)
    );
}
