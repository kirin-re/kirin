//! Run with KIRIN_KUNA=/path/to/kuna cargo test -p kirin-kuna --test live -- --ignored.
#![cfg(all(target_os = "linux", target_arch = "x86_64"))]
use kirin_kuna::{Cancellation, Error, Kuna};
use std::{path::PathBuf, process::Command};
struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn fixture() -> Fixture {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("kirin-engine-{}-{unique}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let fixture = Fixture(dir);
    let source = fixture.0.join("source.S");
    std::fs::write(&source, include_str!("fixtures/example.S")).unwrap();
    let status = Command::new("cc")
        .args(["-nostdlib", "-no-pie", "-Wl,--build-id=none"])
        .arg(&source)
        .arg("-o")
        .arg(fixture.0.join("example"))
        .status()
        .unwrap();
    assert!(status.success());
    fixture
}

#[test]
#[ignore = "requires the pinned Kuna executable and an x86-64 C toolchain"]
fn decompiler_annotations_round_trip_and_report_rejections() {
    use kirin_domain::pseudocode::Annotation;
    let fixture = fixture();
    let engine = Kuna::discover();
    let cancel = Cancellation::default();
    let input = fixture.0.join("example");
    let analysis = engine.analyze(&input, &cancel).unwrap();
    let function = analysis
        .program
        .functions
        .iter()
        .find(|f| f.name == "helper")
        .unwrap();
    let original = engine
        .decompile(&input, &analysis.program, function.start, &cancel)
        .unwrap();
    let parameter = original
        .variables
        .iter()
        .find(|v| v.kind == "arg")
        .expect("parameter metadata");
    // Kuna's inventory can use the internal parameter name while C prints a0.
    // This fixture establishes the displayed selector explicitly; consumers must
    // resolve such aliases, not assume inventory.name is always editable text.
    assert_eq!(parameter.arg_index, Some(0));
    assert!(original.code.contains("int a0"));
    let code = engine
        .decompile_with_annotations(
            &input,
            &analysis.program,
            function.start,
            &[
                Annotation::RenameLocal {
                    selector: "a0".into(),
                    name: "input_value".into(),
                },
                Annotation::Comment {
                    address: function.start,
                    text: "Check input\nKeep both paths".into(),
                },
            ],
            &cancel,
        )
        .unwrap();
    assert!(code.variables.iter().any(|v| v.name == "input_value"));
    assert!(code.code.contains("input_value"));
    assert!(code.code.contains("Check input"));
    assert!(code.code.contains("Keep both paths"));
    assert!(!code.mappings.is_empty());
    assert!(
        code.mappings
            .iter()
            .all(|m| code.line_range(m.line).is_some())
    );
    let error = engine
        .decompile_with_annotations(
            &input,
            &analysis.program,
            function.start,
            &[Annotation::RenameLocal {
                selector: "no_such_variable".into(),
                name: "result".into(),
            }],
            &cancel,
        )
        .unwrap_err();
    assert!(
        error.to_string().contains("Annotation was not applied"),
        "{error}"
    );
}
#[test]
#[ignore = "requires the pinned Kuna executable and an x86-64 C toolchain"]
fn real_binary_has_semantic_calls_cfg_strings_and_mapped_gaps() {
    let fixture = fixture();
    let analysis = Kuna::discover()
        .analyze(&fixture.0.join("example"), &Cancellation::default())
        .unwrap();
    let program = &analysis.program;
    assert!(program.image.starts_with("sha256:"));
    let file = std::fs::read(&analysis.input).unwrap();
    assert!(!program.memory.is_empty());
    for block in &program.memory {
        let offset = usize::try_from(block.file_offset).unwrap();
        assert_eq!(&*block.bytes, &file[offset..offset + block.bytes.len()]);
        for (offset, byte) in block.bytes.iter().enumerate() {
            assert_eq!(program.byte_at(block.start + offset as u64), Some(*byte));
        }
    }
    for instruction in &program.instructions {
        for (offset, byte) in instruction.bytes.iter().enumerate() {
            assert_eq!(
                program.byte_at(instruction.address + offset as u64),
                Some(*byte)
            );
        }
    }
    let helper = program
        .functions
        .iter()
        .find(|f| f.name == "helper")
        .expect("helper symbol");
    assert!(
        program
            .instructions
            .iter()
            .any(|i| i.mnemonic.eq_ignore_ascii_case("call") && i.target == Some(helper.start))
    );
    assert!(
        program
            .instructions
            .iter()
            .any(|instruction| instruction.target == Some(helper.start)
                && instruction.reference_kind == kirin_domain::program::ReferenceKind::Call)
    );
    assert!(
        program
            .instructions
            .iter()
            .any(|instruction| instruction.address >= helper.start
                && instruction.address < helper.end
                && instruction.reference_kind
                    == kirin_domain::program::ReferenceKind::ConditionalBranch)
    );
    let greeting = program
        .data
        .iter()
        .find(|data| data.display.contains("Kirin fixture string"))
        .unwrap();
    assert!(
        program
            .instructions
            .iter()
            .flat_map(|instruction| &instruction.memory_references)
            .any(|reference| reference.address == greeting.address
                && reference.kind == kirin_domain::program::ReferenceKind::Read)
    );
    assert!(
        program
            .instructions
            .iter()
            .flat_map(|instruction| &instruction.memory_references)
            .any(
                |reference| reference.kind == kirin_domain::program::ReferenceKind::Write
                    && program
                        .regions
                        .iter()
                        .any(|region| region.contains(reference.address))
            )
    );
    assert!(program.instructions.iter().any(|instruction| {
        instruction.mnemonic.eq_ignore_ascii_case("lea")
            && instruction.memory_references.iter().any(|reference| {
                reference.address == greeting.address
                    && reference.kind == kirin_domain::program::ReferenceKind::Address
            })
    }));
    assert_eq!(helper.blocks.len(), 3);
    assert!(
        helper
            .blocks
            .iter()
            .any(|b| b.edges.iter().any(|e| e.label == "true")
                && b.edges.iter().any(|e| e.label == "false"))
    );
    assert!(
        program
            .data
            .iter()
            .any(|d| d.display.contains("Kirin fixture string"))
    );
    assert!(
        program
            .regions
            .iter()
            .any(|r| r.executable && r.start >= 0x400000)
    );
    assert!(analysis.notes.is_empty(), "{:?}", analysis.notes);
    assert!(program.listing().is_ok());
    let pseudocode = Kuna::discover()
        .decompile(
            &analysis.input,
            program,
            helper.start,
            &Cancellation::default(),
        )
        .unwrap();
    assert_eq!(pseudocode.function.virtual_address, helper.start);
    assert!(pseudocode.code.contains("return"));
    assert!(!pseudocode.mapped_ranges(helper.start).is_empty());
    assert!(
        pseudocode
            .mappings
            .iter()
            .all(|m| pseudocode.line_range(m.line).is_some())
    );
    std::fs::write(&analysis.input, b"changed input").unwrap();
    assert!(
        Kuna::discover()
            .decompile(
                &analysis.input,
                program,
                helper.start,
                &Cancellation::default()
            )
            .unwrap_err()
            .to_string()
            .contains("Input changed")
    );
}
#[test]
#[ignore = "requires the pinned Kuna executable"]
fn cancelled_open_does_not_start_engine_work() {
    let cancel = Cancellation::default();
    cancel.cancel();
    assert!(matches!(
        Kuna::discover().analyze(std::path::Path::new("/bin/true"), &cancel),
        Err(Error::Cancelled)
    ));
}

#[test]
#[ignore = "requires the pinned Kuna executable and an x86-64 C toolchain"]
fn incremental_decode_reaches_beyond_startup_budget_and_preserves_existing_analysis() {
    let fixture = fixture();
    let source = fixture.0.join("far.S");
    std::fs::write(&source, format!("{}\n.section .text\n.space 70000,0x90\n.global distant\n.type distant,@function\ndistant:\n mov $42,%eax\n ret\n.size distant,.-distant\n", include_str!("fixtures/example.S"))).unwrap();
    let binary = fixture.0.join("far");
    assert!(
        Command::new("cc")
            .args(["-nostdlib", "-no-pie", "-Wl,--build-id=none"])
            .arg(&source)
            .arg("-o")
            .arg(&binary)
            .status()
            .unwrap()
            .success()
    );
    let kuna = Kuna::discover();
    let original = kuna
        .analyze(&binary, &Cancellation::default())
        .unwrap()
        .program;
    let distant = original
        .functions
        .iter()
        .find(|f| f.name == "distant")
        .unwrap();
    assert!(
        original
            .instructions
            .iter()
            .all(|i| i.address < distant.start)
    );
    assert!(distant.blocks.is_empty());
    let helper = original
        .functions
        .iter()
        .find(|f| f.name == "helper")
        .unwrap();
    let (updated, notes) = kuna
        .decode_function(&binary, &original, distant.start, &Cancellation::default())
        .unwrap();
    assert!(notes.is_empty(), "{notes:?}");
    assert_eq!(updated.revision, original.revision + 1);
    assert_eq!(updated.instructions.len(), original.instructions.len() + 2);
    assert_eq!(
        serde_json::to_value(&updated.instructions[..original.instructions.len()]).unwrap(),
        serde_json::to_value(&original.instructions).unwrap()
    );
    assert_eq!(
        serde_json::to_value(
            updated
                .functions
                .iter()
                .find(|f| f.name == "helper")
                .unwrap()
        )
        .unwrap(),
        serde_json::to_value(helper).unwrap()
    );
    assert!(
        !updated
            .functions
            .iter()
            .find(|f| f.name == "distant")
            .unwrap()
            .blocks
            .is_empty()
    );
    assert!(updated.listing().is_ok());
    // Manual decoding does not require a symbol, function record, or DWARF.
    let mut unclassified = original.clone();
    unclassified.functions.retain(|f| f.start != distant.start);
    let (manual, _) = kuna
        .decode_range(
            &binary,
            &unclassified,
            distant.start..distant.end,
            &Cancellation::default(),
        )
        .unwrap();
    assert!(manual.function_at(distant.start).is_none());
    assert_eq!(manual.instructions.last().unwrap().mnemonic.as_ref(), "RET");
    assert_eq!(manual.instructions.len(), original.instructions.len() + 2);
    assert!(manual.listing().is_ok());
    // A truncated last instruction must not consume bytes outside the range.
    let (partial, notes) = kuna
        .decode_range(
            &binary,
            &unclassified,
            distant.start - 1..distant.start + 1,
            &Cancellation::default(),
        )
        .unwrap();
    assert!(!notes.is_empty());
    assert_eq!(
        partial.instructions.last().unwrap().address,
        distant.start - 1
    );
    assert_eq!(partial.instructions.last().unwrap().bytes, [0x90]);
    // Invalid ranges fail before invoking the engine, even with no executable.
    for range in [distant.start..distant.start, 0..u64::MAX] {
        assert!(matches!(
            Kuna::new("/nonexistent-kirin-test-engine").decode_range(
                &binary,
                &unclassified,
                range,
                &Cancellation::default()
            ),
            Err(Error::Protocol(_))
        ));
    }
    let cancelled = Cancellation::default();
    cancelled.cancel();
    assert!(matches!(
        kuna.decode_function(&binary, &original, distant.start, &cancelled),
        Err(Error::Cancelled)
    ));
    std::fs::write(&binary, b"changed").unwrap();
    assert!(
        kuna.decode_function(&binary, &original, distant.start, &Cancellation::default())
            .unwrap_err()
            .to_string()
            .contains("Input changed")
    );
}

#[test]
#[ignore = "requires the pinned Kuna executable"]
fn raw_images_decode_decompile_and_keep_interpretations_separate() {
    use kirin_domain::raw_image::{RawImage, TARGETS};
    let dir = tempfile::tempdir().unwrap();
    let engine = Kuna::discover();
    let cancel = Cancellation::default();
    for (target, bytes) in [
        (0, vec![0xb8, 42, 0, 0, 0, 0xc3]),
        (1, vec![0xb8, 42, 0, 0, 0, 0xc3]),
        (2, vec![0x40, 0x05, 0x80, 0x52, 0xc0, 0x03, 0x5f, 0xd6]),
        (3, vec![0x2a, 0x00, 0xa0, 0xe3, 0x1e, 0xff, 0x2f, 0xe1]),
        (4, vec![0x2a, 0x20, 0x70, 0x47]),
        (
            5,
            vec![0x24, 0x02, 0x00, 0x2a, 0x03, 0xe0, 0x00, 0x08, 0, 0, 0, 0],
        ),
        (
            6,
            vec![0x2a, 0x00, 0x02, 0x24, 0x08, 0x00, 0xe0, 0x03, 0, 0, 0, 0],
        ),
        (7, vec![0x38, 0x60, 0x00, 0x2a, 0x4e, 0x80, 0x00, 0x20]),
        (8, vec![0x13, 0x05, 0xa0, 0x02, 0x67, 0x80, 0x00, 0x00]),
    ] {
        let input = dir.path().join(format!("raw-{target}.bin"));
        std::fs::write(&input, &bytes).unwrap();
        let raw = RawImage {
            target: TARGETS[target].1.into(),
            isa: TARGETS[target].2.map(str::to_owned),
            base: 0x4000,
            entry: 0x4000,
            block_name: "ROM".into(),
            writable: false,
            source_identity: Kuna::image_identity(&input).unwrap(),
        };
        let mut analysis = engine.analyze_raw(&input, &raw, &cancel).unwrap();
        assert_eq!(analysis.program.memory[0].bytes.as_ref(), bytes.as_slice());
        assert_eq!(analysis.program.functions[0].start, 0x4000);
        assert_eq!(analysis.program.instructions[0].address, 0x4000);
        let code = engine
            .decompile(&input, &analysis.program, 0x4000, &cancel)
            .unwrap();
        assert!(
            code.code.contains("42") || code.code.contains("0x2a"),
            "{}",
            code.code
        );
        analysis.program.instructions.clear();
        let session = kirin_kuna::DecodeSession::new(&input, &analysis.program, &cancel).unwrap();
        session
            .decode_function(&mut analysis.program, 0x4000, &cancel)
            .unwrap();
        assert_eq!(analysis.program.instructions[0].address, 0x4000);
        let mut moved = raw.clone();
        moved.base = 0x8000;
        moved.entry = 0x8000;
        let other = engine.analyze_raw(&input, &moved, &cancel).unwrap();
        assert_ne!(other.program.image, analysis.program.image);
        assert_eq!(other.program.instructions[0].address, 0x8000);
        std::fs::write(&input, vec![0; bytes.len()]).unwrap();
        assert!(
            engine
                .decompile(&input, &analysis.program, 0x4000, &cancel)
                .is_err()
        );
        assert!(Kuna::raw_memory(&input, &raw).is_err());
    }
}

#[test]
#[ignore = "requires the pinned Kuna executable"]
fn raw_import_keeps_bytes_when_entry_is_not_decodable() {
    let input = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(input.path(), [0x0f]).unwrap();
    let raw = kirin_domain::raw_image::RawImage {
        target: "x86:LE:64:default:gcc".into(),
        isa: None,
        base: 0x4000,
        entry: 0x4000,
        block_name: "ROM".into(),
        writable: false,
        source_identity: Kuna::image_identity(input.path()).unwrap(),
    };
    let analysis = Kuna::discover()
        .analyze_raw(input.path(), &raw, &Cancellation::default())
        .unwrap();
    assert_eq!(analysis.program.memory[0].bytes.as_ref(), [0x0f]);
    assert!(analysis.program.instructions.is_empty());
    assert!(!analysis.notes.is_empty());
}
