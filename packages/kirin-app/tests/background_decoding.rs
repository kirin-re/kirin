//! Tests of the background decoding worker against a live engine.
//!
//! They need kirin-engine and a system ELF file.

use kirin_app::{
    analysis::decode::{background::BackgroundAnalysis, undecoded_function},
    knowledge::{Classification, ClassifiedRange},
};
#[test]
#[ignore = "requires Kuna 1.1007 and /usr/bin/ls"]
fn automatic_queue_finishes_without_navigation_preserves_override_and_detects_mutation() {
    let path = std::env::temp_dir().join(format!("kirin-background-live-{}", std::process::id()));
    std::fs::copy("/usr/bin/ls", &path).unwrap();
    let opened = kirin_analysis::Engine::discover()
        .analyze_with(&path, None, &Default::default(), &Default::default())
        .unwrap();
    let excluded = opened.program.functions.last().unwrap().clone();
    let ranges = vec![ClassifiedRange {
        range: excluded.start..excluded.end,
        classification: Classification::Undefined,
    }];
    let analysis = BackgroundAnalysis::default();
    let mut program = std::sync::Arc::new(opened.program);
    let started = std::time::Instant::now();

    while !analysis.idle() {
        let batch = analysis
            .run_batch(
                &path,
                &program,
                &ranges,
                &Default::default(),
                &Default::default(),
            )
            .unwrap();
        if let Some(view) = batch.view {
            program = view.program;
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(30));
    }

    assert!(undecoded_function(&program, excluded.start).is_some());
    assert!(
        !program
            .instructions
            .iter()
            .any(|i| excluded.start <= i.address && i.address < excluded.end)
    );
    assert_eq!(analysis.progress().failed, 0);
    analysis.reconcile_assertions(&[]); // Undo must restore excluded work to the queue.
    assert!(!analysis.idle());
    let batch = analysis
        .run_batch(
            &path,
            &program,
            &[],
            &Default::default(),
            &Default::default(),
        )
        .unwrap();
    if let Some(view) = batch.view {
        program = view.program;
    }
    assert!(undecoded_function(&program, excluded.start).is_none());
    let mut bytes = std::fs::read(&path).unwrap();
    bytes[0] ^= 1;
    std::fs::write(&path, bytes).unwrap();
    let error = analysis
        .run_batch(
            &path,
            &program,
            &[],
            &Default::default(),
            &Default::default(),
        )
        .err()
        .unwrap();
    let changed = kirin_analysis::Error::Refused(kirin_core::note::Refusal::InputChanged);
    assert_eq!(error, kirin_app::analysis::messages::error_text(&changed));
    std::fs::remove_file(path).unwrap();
}
