//! Benchmark for building and querying a dense program's listing.
//!
//! It needs no engine or GUI. The optional first two arguments are the instruction count and the
//! region count. Prints the process's resident memory from `/proc`.

use kirin_app::program_view::linear::Listing;
use kirin_core::program::{Instruction, Region, sample};
use std::{hint::black_box, time::Instant};
fn main() {
    let count: u64 = std::env::args()
        .nth(1)
        .unwrap_or("500000".into())
        .parse()
        .unwrap();
    let region_count: u64 = std::env::args()
        .nth(2)
        .unwrap_or("1".into())
        .parse()
        .unwrap();
    assert!(count > 0 && region_count > 0 && region_count <= count);
    let mut program = sample();
    program.functions.clear();
    std::sync::Arc::make_mut(&mut program.data).clear();
    program.regions = (0..region_count)
        .map(|index| {
            let start = 0x1000 + (index * count / region_count) * 4;
            let end = 0x1000
                + ((index + 1) * count / region_count) * 4
                + if index + 1 == region_count { 16 } else { 0 };
            Region {
                name: format!("dense.{index}"),
                start,
                length: end - start,
                readable: true,
                writable: false,
                executable: true,
            }
        })
        .collect();
    program.instructions = (0..count)
        .map(|index| Instruction {
            address: 0x1000 + index * 4,
            bytes: vec![0x48, 0x83, 0xc0, 0x01].into(),
            mnemonic: "add".into(),
            operands: "rax, 1".into(),
            target: None,
            reference_kind: Default::default(),
            memory_references: Default::default(),
            filler: false,
            operand_pieces: Default::default(),
        })
        .collect();
    let started = Instant::now();
    let listing = Listing::new(&program).unwrap();
    println!(
        "instructions={count} regions={region_count} build_ms={:.3}",
        started.elapsed().as_secs_f64() * 1000.
    );
    let mut timings = Vec::new();

    for index in 0..2048u64 {
        let address = 0x1000 + (index * count / 2048) * 4 + 1;
        let started = Instant::now();
        assert!(black_box(listing.row_for_address(black_box(address))).is_some());
        timings.push(started.elapsed().as_nanos());
    }
    timings.sort_unstable();
    println!(
        "lookup_p50_ns={} lookup_p95_ns={}",
        timings[1024],
        timings[2048 * 95 / 100]
    );

    if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
        for line in status
            .lines()
            .filter(|line| line.starts_with("VmRSS:") || line.starts_with("VmHWM:"))
        {
            println!("{line}");
        }
    }
}
