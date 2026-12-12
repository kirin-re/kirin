//! Tests of the provenance of a raw import after cache loss and memory edits.
//!
//! The two tests that rerun themselves give the child process its own XDG data, state, and cache
//! directories.

use kirin_app::{
    analysis::open::{self, OpenRequest, Target},
    project,
};
use kirin_core::raw_image::RawImage;

//
// MARK: Provenance
//

#[test]
#[ignore = "requires kirin-engine"]
fn raw_import_survives_cache_loss_and_memory_edits() {
    let Some(root) = std::env::var_os("KIRIN_RAW_TEST_ROOT") else {
        let root = std::env::temp_dir().join(format!("kirin-raw-test-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "raw_import_survives_cache_loss_and_memory_edits",
                "--ignored",
                "--nocapture",
            ])
            .env("KIRIN_RAW_TEST_ROOT", &root)
            .env("XDG_DATA_HOME", root.join("data"))
            .env("XDG_STATE_HOME", root.join("state"))
            .env("XDG_CACHE_HOME", root.join("cache"))
            .status()
            .unwrap();
        std::fs::remove_dir_all(root).unwrap();
        assert!(result.success());
        return;
    };
    let root = std::path::PathBuf::from(root);
    let input = root.join("firmware.bin");
    std::fs::write(&input, [0xb8, 42, 0, 0, 0, 0xc3]).unwrap();
    let raw = RawImage::whole_file(
        "x86:LE:64:default:gcc",
        &open::source_identity(&input).unwrap(),
        0x4000,
        6,
    );
    let at_entry = kirin_core::analysis::AnalysisOptions {
        entry: Some(0x4000),
        ..Default::default()
    };

    // Importing loads the program without analysis. As with any other file, the user chooses
    // whether to analyze it. A project created from the import reopens unanalyzed.
    let loaded = OpenRequest::default()
        .load(Target::Raw {
            file: &input,
            raw: &raw,
        })
        .unwrap()
        .program;
    assert!(loaded.analysis.is_none());
    assert!(loaded.functions.is_empty() && loaded.data.is_empty());
    assert!(loaded.instructions.is_empty() && loaded.evidence.strings.is_empty());
    let unanalyzed = project::create(&loaded, Some(&input)).unwrap();
    let reopened = project::open(unanalyzed.project_path()).unwrap();
    let again = OpenRequest::default()
        .load_program(&reopened.programs[0])
        .unwrap();
    assert!(again.0.program.analysis.is_none() && again.1.is_none());
    assert!(again.0.program.functions.is_empty());
    let opened = OpenRequest::default()
        .open(
            Target::Raw {
                file: &input,
                raw: &raw,
            },
            &at_entry,
        )
        .unwrap();
    assert_eq!(opened.program.functions[0].name, "entry");
    assert_eq!(opened.program.raw_entry(), Some(0x4000));
    let knowledge = project::create(&opened.program, Some(&input)).unwrap();
    let snapshot = kirin_project::Store::open(knowledge.project_path())
        .unwrap()
        .snapshot()
        .unwrap();

    assert_eq!(
        snapshot.images[0].sha256,
        raw.source_identity.strip_prefix("sha256:").unwrap()
    );
    assert_ne!(snapshot.images[0].id, raw.source_identity);
    assert_eq!(
        snapshot.images[0].primary_source.as_deref(),
        Some(raw.source_identity.as_str())
    );
    assert_eq!(
        snapshot.extensions["kirin.raw-import"].value["images"][&opened.program.image]["regions"]
            [0]["address"],
        0x4000
    );

    let mut layout = kirin_app::memory::layout::Layout::from_program(&opened.program);
    layout.blocks[0].name = "Code".into();
    let updated = knowledge
        .edit_memory_layout(
            knowledge.revision(),
            &opened.program,
            Some(&input),
            Some(layout),
        )
        .unwrap();
    assert!(updated.revision() > knowledge.revision());
    let file = root.join("firmware.kirin");
    project::save(&updated, &file).unwrap();
    project::discard(&updated);

    // Without the cache or the original file, the project still opens. Its embedded bytes are
    // unpacked for the engine.
    std::fs::remove_dir_all(root.join("cache")).unwrap();
    std::fs::rename(&input, root.join("moved.bin")).unwrap();
    let reloaded = project::open(&file).unwrap();
    let source = reloaded.programs[0].source.clone().unwrap();
    assert_eq!(reloaded.programs[0].image, opened.program.image);
    assert_ne!(source, input);
    let settings = reloaded.programs[0].raw.clone().unwrap();
    assert_eq!(settings, raw);
    let reopened = OpenRequest::default()
        .open(
            Target::Raw {
                file: &source,
                raw: &settings,
            },
            &Default::default(),
        )
        .unwrap();
    assert_eq!(reopened.program.image, opened.program.image);
    assert_eq!(reopened.program.raw_image.as_ref(), Some(&raw));
    assert_eq!(
        reopened.program.memory[0].bytes.as_ref(),
        [0xb8, 42, 0, 0, 0, 0xc3]
    );

    let saved = &reloaded.knowledge;
    assert_eq!(saved.revision(), updated.revision());
    assert_eq!(
        saved
            .memory_layout(&reopened.program)
            .unwrap()
            .unwrap()
            .blocks[0]
            .name,
        "Code"
    );

    project::discard(saved);
    let mut second = raw.clone();
    second.regions[0].address = 0x8000;
    let other = OpenRequest::default()
        .open(
            Target::Raw {
                file: &source,
                raw: &second,
            },
            &Default::default(),
        )
        .unwrap();
    assert_ne!(other.program.image, opened.program.image);

    // A second file contains the bytes of the region at 0x9000 of the same import.
    let rom = root.join("rom.bin");
    std::fs::write(&rom, [0x90, 0xb8, 7, 0, 0, 0, 0xc3]).unwrap();
    let rom_file = project::identify(&rom).unwrap();
    let mut two = settings.clone();
    two.regions = vec![
        kirin_core::raw_image::RawRegion {
            name: "code".into(),
            offset: 0,
            length: 6,
            readable: true,
            writable: false,
            executable: true,
            address: 0x4000,
            initialized: None,
            source: None,
            volatile: false,
        },
        kirin_core::raw_image::RawRegion {
            name: "rom".into(),
            offset: 1,
            length: 6,
            readable: true,
            writable: false,
            executable: true,
            address: 0x9000,
            initialized: None,
            source: Some(rom_file.id.clone()),
            volatile: false,
        },
    ];

    let both = OpenRequest::default()
        .open(
            Target::Raw {
                file: &source,
                raw: &two,
            },
            &Default::default(),
        )
        .unwrap();
    assert_ne!(both.program.image, opened.program.image);
    let block = both
        .program
        .memory
        .iter()
        .find(|block| block.start == 0x9000)
        .unwrap();
    assert_eq!(block.bytes.as_ref(), [0xb8, 7, 0, 0, 0, 0xc3]);
    assert_eq!(block.source.as_deref(), Some(rom_file.id.as_str()));

    // The project embeds both files, so it reopens after the rom file and cache are gone.
    let knowledge = project::create(&both.program, Some(&source)).unwrap();
    assert_eq!(knowledge.sources().len(), 2);
    let file = root.join("two.kirin");
    project::save(&knowledge, &file).unwrap();
    project::discard(&knowledge);
    std::fs::remove_file(&rom).unwrap();
    std::fs::remove_dir_all(root.join("cache")).unwrap();
    let again = project::open(&file).unwrap();
    let rerun = OpenRequest::default()
        .open(
            Target::Raw {
                file: again.programs[0].source.as_ref().unwrap(),
                raw: again.programs[0].raw.as_ref().unwrap(),
            },
            &Default::default(),
        )
        .unwrap();
    assert_eq!(rerun.program.image, both.program.image);
    let block = rerun
        .program
        .memory
        .iter()
        .find(|block| block.start == 0x9000)
        .unwrap();
    assert_eq!(block.bytes.as_ref(), [0xb8, 7, 0, 0, 0, 0xc3]);
    project::discard(&again.knowledge);
}

//
// MARK: Decoding
//

/// Checks that a raw image without an entry is analyzed only from its seeds.
///
/// Analysis decodes from each seed. The calls that a seed reaches grow the analysis into functions.
/// An entry starts analysis without any seeds.
#[test]
#[ignore = "requires kirin-engine"]
fn raw_import_without_entry_grows_from_seeds() {
    let Some(root) = std::env::var_os("KIRIN_RAW_TEST_ROOT") else {
        let root = std::env::temp_dir().join(format!("kirin-raw-seed-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "raw_import_without_entry_grows_from_seeds",
                "--ignored",
                "--nocapture",
            ])
            .env("KIRIN_RAW_TEST_ROOT", &root)
            .env("XDG_DATA_HOME", root.join("data"))
            .env("XDG_STATE_HOME", root.join("state"))
            .env("XDG_CACHE_HOME", root.join("cache"))
            .status()
            .unwrap();
        std::fs::remove_dir_all(root).unwrap();
        assert!(result.success());
        return;
    };

    use kirin_app::analysis::decode::background::BackgroundAnalysis;
    let input = std::path::PathBuf::from(root).join("firmware.bin");

    // 0x4000: call 0x400c; ret. 0x4006: six bytes of data. 0x400c: mov eax, 42; ret.
    let mut bytes = vec![0xe8, 0x07, 0, 0, 0, 0xc3];
    bytes.extend([0xff; 6]);
    bytes.extend([0xb8, 42, 0, 0, 0, 0xc3]);
    std::fs::write(&input, &bytes).unwrap();
    let raw = RawImage::whole_file(
        "x86:LE:64:default:gcc",
        &open::source_identity(&input).unwrap(),
        0x4000,
        bytes.len() as u64,
    );
    let opened = OpenRequest::default()
        .open(
            Target::Raw {
                file: &input,
                raw: &raw,
            },
            &Default::default(),
        )
        .unwrap();
    assert!(opened.program.functions.is_empty());
    assert!(opened.program.instructions.is_empty());
    let grow = |program: kirin_core::program::Program,
                seeds: &std::collections::BTreeMap<u64, Option<String>>| {
        let analysis = BackgroundAnalysis::default();
        let mut program = std::sync::Arc::new(program);
        let started = std::time::Instant::now();
        loop {
            analysis.reconcile_seeds(program.seeds != *seeds);
            if analysis.idle() {
                break;
            }
            if let Some(view) = analysis
                .run_batch(&input, &program, &[], seeds, &Default::default())
                .unwrap()
                .view
            {
                program = view.program;
            }
            assert!(started.elapsed() < std::time::Duration::from_secs(60));
        }
        program
    };

    // Without seeds, nothing is decoded.
    let idle = grow(opened.program.clone(), &Default::default());
    assert!(idle.instructions.is_empty());
    let seeds = [(0x4000, None)].into();
    let grown = grow(opened.program, &seeds);
    assert_eq!(grown.seeds, seeds);

    // Decoding from a seed creates no function. The code at 0x4000 belongs to no function, and only
    // the call target becomes one.
    let starts: Vec<u64> = grown.functions.iter().map(|f| f.start).collect();
    assert_eq!(starts, [0x400c], "the call target becomes a function");
    assert!(grown.function_at(0x4000).is_none());

    for address in [0x4000, 0x4005, 0x400c] {
        assert!(
            grown.instructions.iter().any(|i| i.address == address),
            "0x{address:x} is decoded"
        );
    }

    assert!(!grown.instructions.iter().any(|i| i.address == 0x4006));

    // Firmware based at zero also grows through calls in its first page.
    let mut zero = raw.clone();
    zero.regions[0].address = 0;
    let opened = OpenRequest::default()
        .open(
            Target::Raw {
                file: &input,
                raw: &zero,
            },
            &Default::default(),
        )
        .unwrap();
    let grown = grow(opened.program, &[(0, None)].into());
    let starts: Vec<u64> = grown.functions.iter().map(|f| f.start).collect();
    assert_eq!(starts, [0xc]);
    assert!(grown.instructions.iter().any(|i| i.address == 0));

    // An entry starts analysis without any seeds.
    let at_entry = kirin_core::analysis::AnalysisOptions {
        entry: Some(0x4000),
        ..Default::default()
    };
    let opened = OpenRequest::default()
        .open(
            Target::Raw {
                file: &input,
                raw: &raw,
            },
            &at_entry,
        )
        .unwrap();
    assert_eq!(opened.program.functions[0].start, 0x4000);
    let grown = grow(opened.program, &Default::default());
    assert!(grown.instructions.iter().any(|i| i.address == 0x400c));
}

/// Decodes a function that only a pointer in data reaches.
///
/// The reference walk does not follow pointers in data, so Kirin finds the function from the
/// pointer instead.
#[test]
#[ignore = "requires kirin-engine"]
fn raw_functions_reached_only_through_data_pointers_are_decoded() {
    use kirin_app::analysis::decode::background::BackgroundAnalysis;
    use kirin_core::raw_image::RawRegion;
    let root = std::env::temp_dir().join(format!(
        "kirin-raw-pointer-{}",
        kirin_app::scratch::unique()
    ));
    std::fs::create_dir(&root).unwrap();
    let input = root.join("firmware.bin");

    // 0x4000: mov rax, [0x8000]; call rax; call 0x4020; ret. 0x4010: mov eax, 42; ret.
    // 0x4020: xor eax, eax; ret. 0x8000, in a data region: the pointer 0x4010.
    let mut bytes = vec![0x48, 0x8b, 0x05, 0xf9, 0x3f, 0, 0, 0xff, 0xd0];
    bytes.extend([0xe8, 0x12, 0, 0, 0, 0xc3]);
    bytes.resize(0x10, 0xcc);
    bytes.extend([0xb8, 42, 0, 0, 0, 0xc3]);
    bytes.resize(0x20, 0xcc);
    bytes.extend([0x31, 0xc0, 0xc3]);
    bytes.resize(0x30, 0xcc);
    bytes.extend(0x4010u64.to_le_bytes());
    std::fs::write(&input, &bytes).unwrap();
    let mut raw = RawImage::whole_file(
        "x86:LE:64:default:gcc",
        &open::source_identity(&input).unwrap(),
        0x4000,
        0x30,
    );
    raw.regions.push(RawRegion {
        executable: false,
        ..RawRegion::file("data", 0x30, 8, 0x8000)
    });
    let options = kirin_core::analysis::AnalysisOptions {
        entry: Some(0x4000),
        ..Default::default()
    };
    let opened = OpenRequest::default()
        .open(
            Target::Raw {
                file: &input,
                raw: &raw,
            },
            &options,
        )
        .unwrap();

    let analysis = BackgroundAnalysis::default();
    let mut program = std::sync::Arc::new(opened.program);
    let started = std::time::Instant::now();
    while !analysis.idle() {
        if let Some(view) = analysis
            .run_batch(
                &input,
                &program,
                &[],
                &Default::default(),
                &Default::default(),
            )
            .unwrap()
            .view
        {
            program = view.program;
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(60));
    }
    std::fs::remove_dir_all(root).unwrap();

    assert!(program.functions.iter().any(|f| f.start == 0x4010));
    for address in [0x4010, 0x4015] {
        assert!(
            program.instructions.iter().any(|i| i.address == address),
            "0x{address:x} is decoded"
        );
    }
}

/// Checks that a Thumb function that ARM code reaches through `blx` is decoded as Thumb in a raw
/// ARM image.
#[test]
#[ignore = "requires kirin-engine"]
fn raw_arm_code_calls_into_thumb_functions() {
    use kirin_app::analysis::decode::background::BackgroundAnalysis;
    let root = std::env::temp_dir().join(format!(
        "kirin-raw-interwork-{}",
        kirin_app::scratch::unique()
    ));
    std::fs::create_dir(&root).unwrap();
    let input = root.join("firmware.bin");

    std::fs::write(
        &input,
        [
            0x02, 0x00, 0x00, 0xfa, // 0x8000: blx 0x8010
            0x05, 0x10, 0xa0, 0xe3, // mov r1, #5
            0x01, 0x00, 0x80, 0xe0, // add r0, r0, r1
            0x1e, 0xff, 0x2f, 0xe1, // bx lr
            0x01, 0x20, // 0x8010, Thumb: movs r0, #1
            0x02, 0x30, // adds r0, #2
            0x03, 0x21, // movs r1, #3
            0x40, 0x18, // adds r0, r0, r1
            0x40, 0x00, // lsls r0, r0, #1
            0x04, 0x38, // subs r0, #4
            0x70, 0x47, // bx lr
        ],
    )
    .unwrap();
    let mut raw = RawImage::whole_file(
        "ARM:LE:32:v8:default",
        &open::source_identity(&input).unwrap(),
        0x8000,
        30,
    );
    raw.isa = Some("arm".into());
    let options = kirin_core::analysis::AnalysisOptions {
        entry: Some(0x8000),
        ..Default::default()
    };
    let opened = OpenRequest::default()
        .open(
            Target::Raw {
                file: &input,
                raw: &raw,
            },
            &options,
        )
        .unwrap();

    let analysis = BackgroundAnalysis::default();
    let mut program = std::sync::Arc::new(opened.program);
    let mut notes = Vec::new();
    let started = std::time::Instant::now();
    while !analysis.idle() {
        let batch = analysis
            .run_batch(
                &input,
                &program,
                &[],
                &Default::default(),
                &Default::default(),
            )
            .unwrap();
        notes.extend(batch.notes);
        if let Some(view) = batch.view {
            program = view.program;
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(60));
    }
    std::fs::remove_dir_all(root).unwrap();

    let listing: Vec<_> = program
        .instructions
        .iter()
        .map(|i| format!("0x{:x} {} {}", i.address, i.mnemonic, i.operands))
        .collect();
    assert!(
        program.functions.iter().any(|f| f.start == 0x8010),
        "0x8010 is a function: {listing:#?}"
    );
    for address in (0x8010..0x801e).step_by(2) {
        assert!(
            program
                .instructions
                .iter()
                .any(|i| i.address == address && i.bytes.len() == 2),
            "0x{address:x} decodes as a Thumb instruction: {listing:#?}\nnotes: {notes:#?}"
        );
    }
}

//
// MARK: Peripherals
//

/// Checks that the engine keeps every read of a register in a volatile MMIO region.
///
/// When a zero-filled region is not volatile, the engine folds two reads of one register into one.
#[test]
#[ignore = "requires kirin-engine"]
fn mmio_regions_keep_every_register_read() {
    use kirin_core::raw_image::RawRegion;
    let root =
        std::env::temp_dir().join(format!("kirin-raw-mmio-{}", kirin_app::scratch::unique()));
    std::fs::create_dir(&root).unwrap();
    let input = root.join("firmware.bin");

    // 0x1000: two reads of the register at 0x4000_1000, then ret.
    let register = "8b042500100040";
    let code = format!("{register}{register}c3");
    let bytes: Vec<u8> = (0..code.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&code[at..at + 2], 16).unwrap())
        .collect();
    std::fs::write(&input, &bytes).unwrap();
    let reads = |volatile: bool| {
        let mut raw = RawImage::whole_file(
            "x86:LE:64:default:gcc",
            &open::source_identity(&input).unwrap(),
            0x1000,
            bytes.len() as u64,
        );
        raw.regions.push(RawRegion {
            writable: true,
            executable: false,
            initialized: Some(0),
            volatile,
            ..RawRegion::file("uart", 0, 0x10, 0x4000_1000)
        });
        let options = kirin_core::analysis::AnalysisOptions {
            entry: Some(0x1000),
            ..Default::default()
        };
        let opened = OpenRequest::default()
            .open(
                Target::Raw {
                    file: &input,
                    raw: &raw,
                },
                &options,
            )
            .unwrap();
        let output = kirin_app::decompile::DecompileRequest::default()
            .run(&input, &opened.program, 0x1000)
            .unwrap();
        output.code.matches("40001000").count()
    };
    let (plain, device) = (reads(false), reads(true));
    std::fs::remove_dir_all(root).unwrap();
    assert_eq!((plain, device), (1, 2));
}

/// Checks that the peripheral registers described by an SVD file are named wherever code reaches
/// them.
///
/// A register in mapped memory is listed as data, and each access is annotated with the register
/// name in the listing. The project embeds the SVD file, so a reopened project still shows the
/// register names after the original file is deleted.
#[test]
#[ignore = "requires kirin-engine"]
fn svd_files_name_registers_and_travel_with_the_project() {
    use kirin_app::analysis::decode::background::BackgroundAnalysis;
    use kirin_core::{program::Program, raw_image::RawRegion};
    const DEVICE: &str = r#"<device schemaVersion="1.3">
  <name>Fixture</name><addressUnitBits>8</addressUnitBits><width>32</width><size>32</size>
  <peripherals><peripheral><name>RCC</name><baseAddress>0x40021000</baseAddress><registers>
    <register><name>CR</name><addressOffset>0</addressOffset></register>
    <register><name>CFGR</name><addressOffset>4</addressOffset><size>16</size></register>
  </registers></peripheral></peripherals>
</device>"#;
    let root = std::env::temp_dir().join(format!("kirin-raw-svd-{}", kirin_app::scratch::unique()));
    std::fs::create_dir(&root).unwrap();
    let dirs = project::Directories {
        working: root.join("working"),
        unpacked: root.join("unpacked"),
    };
    let input = root.join("firmware.bin");
    let svd = root.join("device.svd");

    // Thumb code that reads RCC_CR into RCC_CFGR through a base register.
    std::fs::write(
        &input,
        [
            0x41, 0xf2, 0x00, 0x01, // movw r1, #0x1000
            0xc4, 0xf2, 0x02, 0x01, // movt r1, #0x4002
            0x08, 0x68, // ldr r0, [r1]
            0x88, 0x80, // strh r0, [r1, #4]
            0x70, 0x47, // bx lr
        ],
    )
    .unwrap();
    std::fs::write(&svd, DEVICE).unwrap();

    // Only RCC_CFGR is in mapped memory.
    let mut raw = RawImage::whole_file(
        "ARM:LE:32:v8:default",
        &open::source_identity(&input).unwrap(),
        0x800_0000,
        14,
    );
    raw.isa = Some("thumb".into());
    raw.regions.push(RawRegion {
        writable: true,
        executable: false,
        initialized: Some(0),
        volatile: true,
        ..RawRegion::file("rcc", 0, 4, 0x4002_1004)
    });
    let options = kirin_core::analysis::AnalysisOptions {
        entry: Some(0x800_0000),
        svd: Some(project::identify(&svd).unwrap().id),
        ..Default::default()
    };
    let decompiled = |program: &Program| {
        kirin_app::decompile::DecompileRequest::default()
            .run(&input, program, 0x800_0000)
            .unwrap()
            .code
    };
    let decoded = |program: Program| {
        let analysis = BackgroundAnalysis::default();
        let mut program = std::sync::Arc::new(program);
        while !analysis.idle() {
            if let Some(view) = analysis
                .run_batch(
                    &input,
                    &program,
                    &[],
                    &Default::default(),
                    &Default::default(),
                )
                .unwrap()
                .view
            {
                program = view.program;
            }
        }
        (*program).clone()
    };
    let listed = |program: &Program, address: u64| {
        let instruction = program
            .instructions
            .iter()
            .find(|instruction| instruction.address == address)
            .unwrap();
        kirin_app::symbols::operands(program, None, address, &instruction.operands, None)
    };

    let opened = OpenRequest::default()
        .open(
            Target::Raw {
                file: &input,
                raw: &raw,
            },
            &options,
        )
        .unwrap();
    let code = decompiled(&opened.program);
    assert!(code.contains("RCC_CFGR = (short)RCC_CR;"), "{code}");

    let program = decoded(opened.program.clone());
    assert!(listed(&program, 0x800_0008).ends_with("; RCC_CR"));
    assert!(listed(&program, 0x800_000a).ends_with("; RCC_CFGR"));
    let data: Vec<_> = kirin_app::inventory::rows(&program, "RCC")
        .into_iter()
        .filter(|row| row.category == kirin_app::inventory::Category::Data && row.address.is_some())
        .map(|row| (row.label, row.address))
        .collect();
    assert_eq!(data, [("RCC_CFGR".to_owned(), Some(0x4002_1004))]);

    let saved = root.join("firmware.kirin");
    let knowledge = project::create_in(&dirs, &opened.program, Some(&input)).unwrap();
    project::save(&knowledge, &saved).unwrap();
    std::fs::remove_file(&svd).unwrap();
    let reopened = project::open_in(&dirs, &saved).unwrap();
    let (again, _) = OpenRequest::default()
        .load_program(&reopened.programs[0])
        .unwrap();
    let code = decompiled(&again.program);
    let names = again.program.peripheral_registers.len();
    std::fs::remove_dir_all(root).unwrap();
    assert!(code.contains("RCC_CFGR = (short)RCC_CR;"), "{code}");
    assert_eq!(names, 2);
}
