//! Analysis results check.
//!
//! This example prints the functions, data, and linkage that analysis finds after background
//! decoding.
//!
//! The run stops when analysis goes idle or pauses, or after 120 seconds.

use kirin_app::analysis::{
    decode::background::BackgroundAnalysis,
    open::{OpenRequest, Target},
};
use kirin_core::data::DataType;
use std::{
    path::Path,
    time::{Duration, Instant},
};
fn main() {
    let path = std::env::args().nth(1).unwrap();
    let opened = OpenRequest::default()
        .open(Target::File(Path::new(&path)), &Default::default())
        .unwrap();
    println!("notes {:?}", opened.notes);
    let mut program = std::sync::Arc::new(opened.program);
    let analysis = BackgroundAnalysis::default();
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(120)
        && !analysis.idle()
        && !analysis.progress().paused
    {
        let batch = analysis
            .run_batch(
                &opened.source,
                &program,
                &[],
                &Default::default(),
                &Default::default(),
            )
            .unwrap();
        if let Some(view) = batch.view {
            program = view.program;
        }
    }

    let p = &program;
    println!(
        "idle {} after {:.1} s",
        analysis.idle(),
        started.elapsed().as_secs_f64()
    );

    let named: Vec<_> = p
        .functions
        .iter()
        .filter(|f| !f.name.starts_with("sub_"))
        .collect();
    let in_text = p
        .functions
        .iter()
        .filter(|f| f.start >= 0x1000004e8 && f.start < 0x1000044f0)
        .count();
    let in_stubs = p
        .functions
        .iter()
        .filter(|f| f.start >= 0x1000044f0 && f.start < 0x100004718)
        .count();

    println!(
        "functions {} (in __text {}, in __stubs {}), named {}, with blocks {}",
        p.functions.len(),
        in_text,
        in_stubs,
        named.len(),
        p.functions.iter().filter(|f| !f.blocks.is_empty()).count()
    );

    println!("instructions {}", p.instructions.len());
    let mut kinds = std::collections::BTreeMap::new();

    for d in p.data.iter() {
        *kinds
            .entry(
                format!("{:?}", d.kind)
                    .split('(')
                    .next()
                    .unwrap()
                    .to_owned(),
            )
            .or_insert(0) += 1;
    }

    println!("data {} {:?}", p.data.len(), kinds);
    println!(
        "strings {}",
        p.data
            .iter()
            .filter(|d| matches!(d.kind, DataType::String(_)))
            .count()
    );

    for d in p
        .data
        .iter()
        .filter(|d| matches!(d.kind, DataType::String(_)))
        .chain(p.data.iter().take(3))
    {
        let refs = p
            .instructions
            .iter()
            .filter(|i| i.memory_references.iter().any(|r| r.address == d.address))
            .count();
        println!(
            "data {:x} {:?} refs {} {}",
            d.address,
            d.kind,
            refs,
            d.display.chars().take(40).collect::<String>()
        );
    }

    let got = p
        .instructions
        .iter()
        .filter(|i| {
            i.memory_references
                .iter()
                .any(|r| (0x100008000..0x1000081b8).contains(&r.address))
        })
        .count();
    let all: usize = p
        .instructions
        .iter()
        .map(|i| i.memory_references.len())
        .sum();

    println!("instructions referencing __got {got}, references {all}");

    if let Ok(path) = std::env::var("REFS") {
        use std::io::Write;
        let mut out = std::fs::File::create(path).unwrap();
        for i in p.instructions.iter() {
            for r in i.memory_references.iter() {
                writeln!(
                    out,
                    "{:x} {:?} {:x} {} {}",
                    i.address, r.kind, r.address, i.mnemonic, i.operands
                )
                .unwrap();
            }
        }
    }

    for i in p.linkage.imports.iter().take(4) {
        println!("demangled import {} = {:?}", i.name, i.demangled);
    }

    for e in p.linkage.exports.iter().take(4) {
        println!("demangled export {} = {:?}", e.name, e.demangled);
    }

    println!("linkage notes {:?}", p.linkage.notes);
    let resolved = kirin_app::linkage::resolve(p);
    println!(
        "placed imports {} (at stubs {}, at slots {})",
        resolved.imports.len(),
        resolved.imports.iter().filter(|r| r.function).count(),
        resolved.imports.iter().filter(|r| !r.function).count()
    );

    for i in p.linkage.imports.iter().take(5) {
        println!(
            "import {} {:?} slot {:x?} stub {:x?}",
            i.name, i.library, i.slot, i.stub
        );
    }

    for d in p
        .data
        .iter()
        .filter(|d| (0x100008000..0x100008018).contains(&d.address))
    {
        println!("got {:x} {:?} {}", d.address, d.kind, d.label);
    }

    println!(
        "imports {} exports {}",
        p.linkage.imports.len(),
        p.linkage.exports.len()
    );

    {
        use std::io::Write;
        let mut out = std::fs::File::create(std::env::var("DUMP").unwrap()).unwrap();
        for f in p.functions.iter() {
            writeln!(out, "{:x} {:x} {}", f.start, f.end, f.name).unwrap();
        }
    }

    for f in named.iter().take(0) {
        println!("named {:x} {}", f.start, f.name);
    }

    let stubs: Vec<_> = p
        .functions
        .iter()
        .filter(|f| f.start >= 0x1000044f0 && f.start < 0x100004718)
        .map(|f| f.name.clone())
        .collect();
    println!("stub names {:?}", &stubs[..stubs.len().min(8)]);
}
