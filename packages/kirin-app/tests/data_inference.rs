//! Automatic data typing on installed binaries. Prints what was inferred so
//! changes to the heuristics can be compared; asserts only structural facts.

use kirin_core::data::{DataType, Scalar};

#[test]
#[ignore = "requires the pinned Kuna executable and installed binaries"]
fn installed_binaries_gain_typed_data_without_breaking_the_listing() {
    let inputs = std::env::var("KIRIN_DATA_INPUTS").unwrap_or("/usr/bin/bash /usr/bin/ls".into());

    for input in inputs.split_whitespace() {
        let analysis = kirin_analysis::Kuna::discover()
            .analyze(input.as_ref(), &Default::default())
            .unwrap();
        let mut program = analysis.program;
        let strings_only = program.data.len();
        let started = std::time::Instant::now();
        kirin_app::analysis::data::infer(&mut program);
        let seconds = started.elapsed().as_secs_f64();
        program.listing().unwrap();
        let mut kinds = std::collections::BTreeMap::<String, usize>::new();
        for item in &program.data {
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
        // Data may sit in executable memory, but never over code.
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

/// A flat image has no symbols, relocations or string inventory, and Kuna maps
/// it as one executable block. Instruction references alone must type its data.
#[test]
#[ignore = "requires the pinned Kuna executable"]
fn raw_images_type_data_from_instruction_references() {
    let input = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/raw-data/x86_64-flat.bin");
    let raw = kirin_core::raw_image::RawImage {
        target: "x86:LE:64:default:gcc".into(),
        isa: None,
        source_identity: kirin_app::analysis::open::source_identity(&input).unwrap(),
        // Partitioned as the import wizard would: code, then read-only data.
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
    let kuna = kirin_analysis::Kuna::discover();
    let cancel = Default::default();
    let options = kirin_core::analysis::AnalysisOptions {
        entry: Some(0x8053),
        ..Default::default()
    };
    let mut program = kuna
        .analyze_raw(&input, &raw, &options, &cancel)
        .unwrap()
        .program;
    assert_eq!(program.regions.len(), 2);

    // The end state of background decoding: every known function decoded.
    let starts: Vec<_> = program.functions.iter().map(|f| f.start).collect();

    for start in starts {
        program = kuna
            .decode_function(&input, &program, start, &cancel)
            .unwrap()
            .0;
    }

    // As raw open does: Kuna has no string inventory without object metadata.
    program.evidence.strings = kirin_app::analysis::data::scan_strings(&program);
    kirin_app::analysis::data::infer(&mut program);
    program.listing().unwrap();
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
