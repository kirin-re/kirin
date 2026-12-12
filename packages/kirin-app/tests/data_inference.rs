//! Data inference tests.
//!
//! These tests check automatic data typing on installed binaries. They print what they infer so
//! that changes to the heuristics can be compared. Their assertions check only structural facts.

use kirin_app::program_view::linear::Listing;
use kirin_core::data::{DataType, Scalar};
use kirin_core::program::Program;
use std::path::Path;

// Runs background decoding on `program` until it is idle and returns the result.
fn decoded(source: &Path, program: Program) -> Program {
    let background = kirin_app::analysis::decode::background::BackgroundAnalysis::default();
    let mut shared = std::sync::Arc::new(program);
    while !background.idle() {
        let batch = background
            .run_batch(
                source,
                &shared,
                &[],
                &Default::default(),
                &Default::default(),
            )
            .unwrap();
        if let Some(view) = batch.view {
            shared = view.program;
        }
    }
    std::sync::Arc::unwrap_or_clone(shared)
}

#[test]
#[ignore = "requires kirin-engine and installed binaries"]
fn installed_binaries_gain_typed_data_without_breaking_the_listing() {
    let inputs = std::env::var("KIRIN_DATA_INPUTS").unwrap_or("/usr/bin/bash /usr/bin/ls".into());

    for input in inputs.split_whitespace() {
        let analysis = kirin_analysis::Engine::discover()
            .analyze_with(
                input.as_ref(),
                None,
                &Default::default(),
                &Default::default(),
            )
            .unwrap();
        let mut program = analysis.program;
        let strings_only = program.data.len();
        let started = std::time::Instant::now();
        kirin_analysis::data::infer(&mut program);
        let seconds = started.elapsed().as_secs_f64();
        Listing::new(&program).unwrap();
        let mut kinds = std::collections::BTreeMap::<String, usize>::new();
        for item in program.data.iter() {
            let kind = match item.kind {
                DataType::Array { element, .. } => format!("{element}[]"),
                kind => kind.to_string(),
            };
            *kinds.entry(kind).or_default() += 1;
        }
        let named = program
            .data
            .iter()
            .filter(|d| !d.label.starts_with("dat_") && !d.label.starts_with("str_"))
            .count();
        let evidence = &program.evidence;
        println!(
            "{input}: {} instructions; evidence {} symbols, {} relocated words, {} strings {:?}; \
             data {strings_only} -> {} ({named} named) in {seconds:.3}s; {kinds:?}",
            program.instructions.len(),
            evidence.symbols.len(),
            evidence.pointers.len(),
            evidence.strings.len(),
            evidence.notes,
            program.data.len(),
        );
        assert!(program.data.len() > strings_only);
        assert!(program.data.iter().any(|d| matches!(
            d.kind,
            DataType::Scalar(Scalar::Pointer)
                | DataType::Array {
                    element: Scalar::Pointer,
                    ..
                }
        )));
        // Data may lie in executable memory, but no data overlaps code.
        assert!(program.data.iter().all(|d| {
            let end = d.address + d.bytes.len() as u64;
            !program
                .instructions
                .iter()
                .any(|i| i.address < end && i.address + i.bytes.len() as u64 > d.address)
                && !program
                    .functions
                    .iter()
                    .any(|f| f.start < end && f.end.max(f.start + 1) > d.address)
        }));
    }
}

/// A flat binary has no object file, so it has no symbols or relocations. Its data is typed
/// from instruction references. Its strings come from a scan of its memory.
#[test]
#[ignore = "requires kirin-engine"]
fn raw_images_type_data_from_instruction_references() {
    let input = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/raw-data/x86_64-flat.bin");
    let raw = kirin_core::raw_image::RawImage {
        target: "x86:LE:64:default:gcc".into(),
        isa: None,
        source_identity: kirin_app::analysis::open::source_identity(&input).unwrap(),
        // The image is split into code and read-only data, the same way as in the import wizard.
        regions: vec![
            kirin_core::raw_image::RawRegion {
                name: "code".into(),
                offset: 0,
                length: 0xa0,
                readable: true,
                writable: false,
                executable: true,
                address: 0x8000,
                initialized: None,
                source: None,
                volatile: false,
            },
            kirin_core::raw_image::RawRegion {
                name: "rodata".into(),
                offset: 0xa0,
                length: 0xa0,
                readable: true,
                writable: false,
                executable: false,
                address: 0x80a0,
                initialized: None,
                source: None,
                volatile: false,
            },
        ],
    };
    let engine = kirin_analysis::Engine::discover();
    let cancel = Default::default();
    let options = kirin_core::analysis::AnalysisOptions {
        entry: Some(0x8053),
        ..Default::default()
    };
    let program = engine
        .analyze_raw(&input, &raw, &options, &cancel)
        .unwrap()
        .program;
    assert_eq!(program.regions.len(), 2);

    // Background decoding starts from the entry that `analyze_raw` turns into a function.
    let mut program = decoded(&input, program);

    // When a raw image is opened, its strings come from a scan of the memory, because a raw image
    // has no object sections for Kuna's string inventory.
    program.evidence.strings = kirin_analysis::data::scan_strings(&program);
    kirin_analysis::data::infer(&mut program);
    Listing::new(&program).unwrap();
    let data: Vec<_> = program
        .data
        .iter()
        .map(|d| (d.address, d.kind.to_string(), d.display.clone()))
        .collect();
    for item in &data {
        println!("{:#x} {} {}", item.0, item.1, item.2);
    }

    let kind = |address| data.iter().find(|d| d.0 == address).map(|d| d.1.as_str());
    for string in [0x80a3, 0x80b1, 0x80b9, 0x80c6] {
        assert_eq!(kind(string), Some("string"), "string at {string:#x}");
    }

    assert!(kind(0x80e0).is_some(), "crc_table");
    assert!(kind(0x8108).is_some(), "ports");
    assert!(
        kind(0x8120).is_some_and(|k| k.starts_with("ptr")),
        "messages"
    );
}

/// A fixed-address executable refers to its data by absolute immediates, and it has relocations
/// only for its import slots. Linked with `-z noseparate-code`, GNU ld places `.rodata` in the
/// executable load segment.
#[test]
#[ignore = "requires kirin-engine and an x86-64 C toolchain"]
fn fixed_address_executables_type_strings_and_pointer_tables() {
    use object::{Object, ObjectSymbol};
    let dir = std::env::temp_dir().join(format!("kirin-fixed-address-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let source = dir.join("fixed.c");
    std::fs::write(
        &source,
        r#"#include <stdio.h>
struct ops { int (*a)(int); int (*b)(int); const char *name; };
__attribute__((noinline)) static int one(int x) { return x * 3 + 1; }
__attribute__((noinline)) static int two(int x) { return x ^ 0x55; }
static const struct ops table = { one, two, "table name" };
const struct ops *volatile current = &table;
static const char greeting[] = "greeting text";
__attribute__((noinline)) int pick(int k) {
    switch (k) {
    case 0: return one(k);
    case 1: return two(k) + 9;
    case 2: return puts("two");
    case 3: return k * k * 7;
    case 4: return puts("four");
    case 5: return 99;
    case 6: return -4;
    case 7: return two(1) * one(2);
    default: return 0;
    }
}
int main(int argc, char **argv) {
    puts(greeting);
    return current->a(argc) + current->b(argc) + pick(argc);
}
"#,
    )
    .unwrap();
    let binary = dir.join("fixed");
    assert!(
        std::process::Command::new("cc")
            .args(["-O1", "-fno-pie", "-no-pie", "-Wl,-z,noseparate-code"])
            .arg(&source)
            .arg("-o")
            .arg(&binary)
            .status()
            .unwrap()
            .success()
    );
    let bytes = std::fs::read(&binary).unwrap();
    let file = object::File::parse(&*bytes).unwrap();
    let address = |name: &str| {
        file.symbols()
            .find(|s| s.name() == Ok(name))
            .unwrap()
            .address()
    };

    let engine = kirin_analysis::Engine::discover();
    let cancel = Default::default();
    let program = engine
        .analyze_with(&binary, None, &Default::default(), &cancel)
        .unwrap()
        .program;

    // Background decoding gives each instruction its memory references, which inference reads.
    let mut program = decoded(&binary, program);
    kirin_analysis::data::infer(&mut program);
    let kind = |address| {
        program
            .data
            .iter()
            .find(|d| d.address == address)
            .map(|d| d.kind.to_string())
    };

    let greeting = address("greeting");
    assert_eq!(kind(greeting).as_deref(), Some("string"));
    assert!(
        program
            .instructions
            .iter()
            .any(|i| i.memory_references.iter().any(|r| r.address == greeting)),
        "no instruction references the string"
    );
    assert_eq!(kind(address("table")).as_deref(), Some("ptr[3]"));
    assert_eq!(kind(address("current")).as_deref(), Some("ptr"));

    // The switch jumps through an absolute table with one entry for each of its eight cases.
    let jump = program
        .instructions
        .iter()
        .find(|i| {
            i.address >= address("pick")
                && i.mnemonic.eq_ignore_ascii_case("jmp")
                && !i.memory_references.is_empty()
        })
        .expect("an indexed jump");
    let table = jump.memory_references[0].address;
    assert_eq!(kind(table).as_deref(), Some("ptr[8]"));
    std::fs::remove_dir_all(&dir).unwrap();
}
