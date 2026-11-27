//! Reproducible startup/background benchmark, with the real adapter and view indexes.
use kirin_application::{decode::background::BackgroundAnalysis, open::OpenRequest};
use std::{
    path::Path,
    time::{Duration, Instant},
};
fn main() {
    let args: Vec<_> = std::env::args().collect();
    let seconds = args
        .get(2)
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(10);
    let start = Instant::now();
    let opened = OpenRequest::default().run(Path::new(&args[1])).unwrap();
    let initial = start.elapsed().as_secs_f64();
    let image = opened.program.image.clone();
    let count = opened.program.functions.len();
    let instructions = opened.program.instructions.len();
    let mut program = std::sync::Arc::new(opened.program);
    let analysis = BackgroundAnalysis::default();
    analysis.prioritize(Some(opened.entry));
    let background = Instant::now();
    let mut batches = Vec::new();
    let mut notes = Vec::new();
    let mut snapshots = Vec::new();
    while background.elapsed() < Duration::from_secs(seconds)
        && !analysis.idle()
        && !analysis.progress().paused
    {
        let start = Instant::now();
        let batch = analysis.run_batch(&opened.source, &program, &[]).unwrap();
        batches.push(start.elapsed().as_secs_f64());
        snapshots.push(batch.snapshot_seconds);
        notes.extend(batch.notes);
        program = batch.view.program;
    }
    // Sample across the inventory, including late entries. This measures the
    // domain lookup used by menu availability, not end-to-end UI latency.
    let mut lookup_ns = Vec::new();
    if !program.functions.is_empty() {
        for index in 0..1024 {
            let address = program.functions
                [(index * program.functions.len() / 1024).min(program.functions.len() - 1)]
            .start;
            let started = Instant::now();
            std::hint::black_box(program.function_at(std::hint::black_box(address)));
            lookup_ns.push(started.elapsed().as_nanos());
        }
    }
    lookup_ns.sort_unstable();
    let lookup_p50_ns = lookup_ns.get(lookup_ns.len() / 2).copied();
    let lookup_p95_ns = lookup_ns.get(lookup_ns.len() * 95 / 100).copied();
    let progress = analysis.progress();
    println!(
        "{}",
        serde_json::json!({"path":args[1],"image":image,"initial_seconds":initial,
        "function_lookup_p50_ns":lookup_p50_ns,"function_lookup_p95_ns":lookup_p95_ns,
        "functions":count,"initial_instructions":instructions,"background_seconds":background.elapsed().as_secs_f64(),
        "attempted":progress.completed,"total":progress.total,"failed":progress.failed,"idle":analysis.idle(),"paused":progress.paused,
        "instructions":program.instructions.len(),"batches_seconds":batches,"snapshot_seconds":snapshots,"notes":notes.into_iter().take(8).collect::<Vec<_>>() })
    );
}
