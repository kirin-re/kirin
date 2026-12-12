//! This benchmark measures the startup and background analysis of one program.
//!
//! It uses the same open and background analysis code as the application and prints its timings and
//! memory use as one JSON line.

use kirin_app::analysis::{
    decode::background::BackgroundAnalysis,
    open::{OpenRequest, Target},
};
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

    // Setting `KIRIN_BENCH_RAW` to `target:base` imports the input as a raw image.
    // Setting `KIRIN_BENCH_ISA` (arm or thumb) or `KIRIN_BENCH_REGIONS` (a JSON array of raw
    // regions) adjusts that import. Setting `KIRIN_BENCH_ENTRY` (hex) gives the entry point.
    let opened = match std::env::var("KIRIN_BENCH_RAW") {
        Ok(spec) => {
            let (target, base) = spec.rsplit_once(':').expect("target:base");
            let path = Path::new(&args[1]);
            let base = u64::from_str_radix(base.trim_start_matches("0x"), 16).unwrap();
            let mut raw = kirin_core::raw_image::RawImage::whole_file(
                target,
                &kirin_app::analysis::open::source_identity(path).unwrap(),
                base,
                std::fs::metadata(path).unwrap().len(),
            );
            raw.isa = std::env::var("KIRIN_BENCH_ISA").ok();
            if let Ok(json) = std::env::var("KIRIN_BENCH_REGIONS") {
                raw.regions = serde_json::from_str(&json).expect("raw regions");
            }
            let options = kirin_core::analysis::AnalysisOptions {
                entry: std::env::var("KIRIN_BENCH_ENTRY")
                    .ok()
                    .and_then(|entry| u64::from_str_radix(entry.trim_start_matches("0x"), 16).ok())
                    .or(Some(base)),
                ..Default::default()
            };
            OpenRequest::default()
                .open(
                    Target::Raw {
                        file: path,
                        raw: &raw,
                    },
                    &options,
                )
                .unwrap()
        }
        Err(_) => OpenRequest::default()
            .open(Target::File(Path::new(&args[1])), &Default::default())
            .unwrap(),
    };
    let initial = start.elapsed().as_secs_f64();
    let initial_functions: Vec<_> = opened
        .program
        .functions
        .iter()
        .map(|f| (f.start, f.end, f.name.clone()))
        .collect();
    let image = opened.program.image.clone();
    let count = opened.program.functions.len();
    let instructions = opened.program.instructions.len();
    let mut program = std::sync::Arc::new(opened.program);
    let analysis = BackgroundAnalysis::default();
    analysis.prioritize(Some(program.entry));
    let background = Instant::now();
    let mut batches = Vec::new();
    let mut notes = Vec::new();
    let mut snapshots = Vec::new();
    let mut references_seconds = None;

    while background.elapsed() < Duration::from_secs(seconds)
        && !analysis.idle()
        && !analysis.progress().paused
    {
        let start = Instant::now();
        let batch = analysis
            .run_batch(
                &opened.source,
                &program,
                &[],
                &Default::default(),
                &Default::default(),
            )
            .unwrap();
        batches.push(start.elapsed().as_secs_f64());
        snapshots.push(batch.snapshot_seconds);
        notes.extend(batch.notes);
        if let Some(view) = batch.view {
            program = view.program;
        }
        if references_seconds.is_none() && program.references.is_complete() {
            references_seconds = Some(background.elapsed().as_secs_f64());
        }
    }

    // The samples are spread evenly over the function list, so late entries are included too. The
    // timed part is the domain lookup that menu availability uses, not end-to-end UI latency.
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

    // Setting `KIRIN_BENCH_DUMP` to `path` writes the functions found before and after background
    // decoding to that file, together with the instructions, notes, and data. The file is used to
    // compare runs.
    if let Ok(path) = std::env::var("KIRIN_BENCH_DUMP") {
        let dump = serde_json::json!({
            "initial_functions": initial_functions,
            "functions": program
                .functions
                .iter()
                .map(|f| serde_json::json!({"start": f.start, "end": f.end, "name": f.name, "noreturn": f.noreturn, "isa": f.isa}))
                .collect::<Vec<_>>(),
            "instructions": program.instructions.iter().map(|i| i.address).collect::<Vec<_>>(),
            "notes": &notes,
            "data": program
                .data
                .iter()
                .map(|d| serde_json::json!({"address": d.address, "len": d.bytes.len(), "label": d.label}))
                .collect::<Vec<_>>(),
        });
        std::fs::write(path, dump.to_string()).unwrap();
    }

    lookup_ns.sort_unstable();
    let lookup_p50_ns = lookup_ns.get(lookup_ns.len() / 2).copied();
    let lookup_p95_ns = lookup_ns.get(lookup_ns.len() * 95 / 100).copied();
    let progress = analysis.progress();

    // Reads the memory of this process only, not the engine children that GNU time also counts.
    let kirin_hwm_kib = std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|status| {
            status
                .lines()
                .find_map(|line| line.strip_prefix("VmHWM:"))
                .and_then(|value| {
                    value
                        .trim()
                        .trim_end_matches("kB")
                        .trim()
                        .parse::<u64>()
                        .ok()
                })
        });

    // The kernel can reclaim mapped source pages even though they count as resident. Heap memory
    // cannot be reclaimed that way, so the two counts are reported separately.
    let status_kib = |field: &str| {
        std::fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|status| {
                status
                    .lines()
                    .find_map(|line| line.strip_prefix(field))
                    .and_then(|value| {
                        value
                            .trim()
                            .trim_end_matches("kB")
                            .trim()
                            .parse::<u64>()
                            .ok()
                    })
            })
    };
    let (rss_anon_kib, rss_file_kib) = (status_kib("RssAnon:"), status_kib("RssFile:"));

    std::hint::black_box(&program);
    println!(
        "{}",
        serde_json::json!({"path":args[1],"kirin_hwm_kib":kirin_hwm_kib,"rss_anon_kib":rss_anon_kib,"rss_file_kib":rss_file_kib,"image":image,"initial_seconds":initial,
        "function_lookup_p50_ns":lookup_p50_ns,"function_lookup_p95_ns":lookup_p95_ns,
        "functions":count,"initial_instructions":instructions,"background_seconds":background.elapsed().as_secs_f64(),
        "attempted":progress.completed,"total":progress.total,"failed":progress.failed,"idle":analysis.idle(),"paused":progress.paused,
        "instructions":program.instructions.len(),"references":program.references.len(),"references_seconds":references_seconds,"batches_seconds":batches,"snapshot_seconds":snapshots,"notes":notes.into_iter().take(8).collect::<Vec<_>>() })
    );
}
