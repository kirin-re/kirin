//! Tests that run `kirin-engine` on binaries built by a local C toolchain.
//!
//! The file compiles only on Linux x86-64, and every test in it is ignored by default because it
//! needs the engine. Run them with `KIRIN_ENGINE=/path/to/kirin-engine cargo test -p kirin-analysis
//! --test live -- --ignored`, or with `agents/tools/check live`. The check builds the engine when
//! `KIRIN_ENGINE` is unset.

#![cfg(all(target_os = "linux", target_arch = "x86_64"))]
use kirin_analysis::{Cancellation, DecodeSession, Engine, Error, references::WalkedCode};
use kirin_core::{note::Refusal, program::Program};
use std::{
    path::{Path, PathBuf},
    process::Command,
};

//
// MARK: Decoding and decompiling
//

// Decodes the function that starts at `address` the way background decoding does. The code
// comes from a complete reference walk of the program.
fn decode_function(
    input: &Path,
    program: &Program,
    address: u64,
    cancel: &Cancellation,
) -> Result<(Program, Vec<kirin_core::note::Note>), Error> {
    let function = program
        .functions
        .starting_at(address)
        .expect("a function starts at the address");
    let session = DecodeSession::new(input, program, cancel)?;
    let roots = kirin_analysis::references::roots(program, &Default::default());
    let walk = session.reference_walk(program, &roots, cancel)?;
    let mut code = WalkedCode::default();
    loop {
        let mut walked = walk.next(None, cancel)?;
        let ended = walked.complete;
        code.add(&mut walked);
        if ended {
            break;
        }
    }
    let decoded = session.decode_walked(program, function.start..function.end, &code, cancel)?;
    let mut updated = program.clone();
    let notes = session.apply(&mut updated, vec![decoded])?;
    Ok((updated, notes))
}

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
#[ignore = "requires kirin-engine and an x86-64 C toolchain"]
fn decompiler_annotations_round_trip_and_report_rejections() {
    use kirin_core::decompiler::Annotation;
    let fixture = fixture();
    let engine = Engine::discover();
    let cancel = Cancellation::default();
    let input = fixture.0.join("example");
    let analysis = engine
        .analyze_with(&input, None, &Default::default(), &cancel)
        .unwrap();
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

    // In Kuna's inventory, a parameter can have an internal name while the C output prints it as
    // a0. The assertions check the displayed selector, a0, because annotations use that name.
    // Callers must resolve such aliases rather than assume that `inventory.name` is editable text.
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
        matches!(error, Error::Refused(Refusal::AnnotationRejected { .. })),
        "{error}"
    );
}

#[test]
#[ignore = "requires kirin-engine and an x86-64 C toolchain"]
fn real_binary_has_semantic_calls_cfg_strings_and_mapped_gaps() {
    let fixture = fixture();
    let analysis = Engine::discover()
        .analyze_with(
            &fixture.0.join("example"),
            None,
            &Default::default(),
            &Cancellation::default(),
        )
        .unwrap();
    // Opening decodes only the entry function. Background decoding adds the other functions
    // and the strings. This test runs both steps itself.
    let helper = analysis
        .program
        .functions
        .iter()
        .find(|f| f.name == "helper")
        .expect("helper symbol")
        .start;
    let cancel = Cancellation::default();
    let (mut program, _) =
        decode_function(&analysis.input, &analysis.program, helper, &cancel).unwrap();
    DecodeSession::new(&analysis.input, &program, &cancel)
        .unwrap()
        .discover_strings(&mut program, &cancel)
        .unwrap();
    let program = &program;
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
                && instruction.reference_kind == kirin_core::program::ReferenceKind::Call)
    );
    assert!(
        program
            .instructions
            .iter()
            .any(|instruction| instruction.address >= helper.start
                && instruction.address < helper.end
                && instruction.reference_kind
                    == kirin_core::program::ReferenceKind::ConditionalBranch)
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
                && reference.kind == kirin_core::program::ReferenceKind::Read)
    );
    assert!(
        program
            .instructions
            .iter()
            .flat_map(|instruction| &instruction.memory_references)
            .any(
                |reference| reference.kind == kirin_core::program::ReferenceKind::Write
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
                    && reference.kind == kirin_core::program::ReferenceKind::Address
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
    assert!(program.check().is_ok());
    let output = Engine::discover()
        .decompile(
            &analysis.input,
            program,
            helper.start,
            &Cancellation::default(),
        )
        .unwrap();
    assert_eq!(output.function.virtual_address, helper.start);
    assert!(output.code.contains("return"));
    assert!(!output.mapped_ranges(helper.start).is_empty());
    assert!(
        output
            .mappings
            .iter()
            .all(|m| output.line_range(m.line).is_some())
    );
    std::fs::write(&analysis.input, b"changed input").unwrap();
    assert!(matches!(
        Engine::discover().decompile(
            &analysis.input,
            program,
            helper.start,
            &Cancellation::default()
        ),
        Err(Error::Refused(Refusal::InputChanged))
    ));
}

#[test]
#[ignore = "requires kirin-engine"]
fn cancelled_open_does_not_start_engine_work() {
    let cancel = Cancellation::default();
    cancel.cancel();
    assert!(matches!(
        Engine::discover().analyze_with(
            std::path::Path::new("/bin/true"),
            None,
            &Default::default(),
            &cancel
        ),
        Err(Error::Cancelled)
    ));
}

#[test]
#[ignore = "requires kirin-engine and an x86-64 C toolchain"]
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
    let engine = Engine::discover();
    let original = engine
        .analyze_with(&binary, None, &Default::default(), &Cancellation::default())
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
    let (updated, notes) =
        decode_function(&binary, &original, distant.start, &Cancellation::default()).unwrap();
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
    assert!(updated.check().is_ok());

    // Decoding a range does not need a function record. The record of `distant` is removed first.
    let mut unclassified = original.clone();
    unclassified.functions.retain(|f| f.start != distant.start);
    let mut manual = unclassified.clone();
    engine
        .decode_ranges(
            &binary,
            &mut manual,
            std::slice::from_ref(&(distant.start..distant.end)),
            &Cancellation::default(),
        )
        .unwrap();
    assert!(manual.function_at(distant.start).is_none());
    assert_eq!(manual.instructions.last().unwrap().mnemonic.as_ref(), "RET");
    assert_eq!(manual.instructions.len(), original.instructions.len() + 2);
    assert!(manual.check().is_ok());

    // A call with adjacent ranges decodes the same instructions as one call per range.
    let mut both = unclassified.clone();
    engine
        .decode_ranges(
            &binary,
            &mut both,
            &[distant.start - 1..distant.start, distant.start..distant.end],
            &Cancellation::default(),
        )
        .unwrap();
    assert_eq!(both.instructions.len(), manual.instructions.len() + 1);
    assert!(
        both.instructions
            .iter()
            .any(|i| i.address == distant.start - 1)
    );

    // An instruction cut short by the end of the range is not decoded. The engine reports a
    // note instead.
    let mut partial = unclassified.clone();
    let notes = engine
        .decode_ranges(
            &binary,
            &mut partial,
            std::slice::from_ref(&(distant.start - 1..distant.start + 1)),
            &Cancellation::default(),
        )
        .unwrap();
    assert!(!notes.is_empty());
    assert_eq!(
        partial.instructions.last().unwrap().address,
        distant.start - 1
    );
    assert_eq!(partial.instructions.last().unwrap().bytes, [0x90]);

    // Invalid ranges are rejected before the engine runs. The executable here does not exist, so
    // a run that reached the engine would fail.
    for range in [distant.start..distant.start, 0..u64::MAX] {
        assert!(matches!(
            Engine::new("/nonexistent-kirin-test-engine").decode_ranges(
                &binary,
                &mut unclassified.clone(),
                &[range],
                &Cancellation::default()
            ),
            Err(Error::Refused(
                Refusal::RangeUnmapped { .. } | Refusal::OverlapsData
            ))
        ));
    }
    let cancelled = Cancellation::default();
    cancelled.cancel();
    assert!(matches!(
        decode_function(&binary, &original, distant.start, &cancelled),
        Err(Error::Cancelled)
    ));
    std::fs::write(&binary, b"changed").unwrap();
    assert!(matches!(
        decode_function(&binary, &original, distant.start, &Cancellation::default()),
        Err(Error::Refused(Refusal::InputChanged))
    ));
}

//
// MARK: Raw images
//

/// The engine offers only the byte-addressed languages of its specs as raw targets.
#[test]
#[ignore = "requires kirin-engine"]
fn raw_targets_are_the_byte_addressed_languages_of_the_engine() {
    let targets = Engine::discover()
        .raw_targets(&Cancellation::default())
        .unwrap();
    let offered = |id: &str| targets.all().iter().find(|target| target.id == id);

    let x86 = offered("x86:LE:64:default:gcc").expect("x86-64 is offered");
    assert_eq!(x86.description, "Intel/AMD 64-bit x86");
    assert!(x86.instruction_sets.is_empty());
    let arm = offered("ARM:LE:32:v8:default").expect("32-bit ARM is offered");
    assert_eq!(arm.instruction_sets, ["arm", "thumb"]);
    assert!(offered("6502:LE:16:default:default").is_some());
    assert!(offered("RISCV:LE:64:RV64GC:gcc").is_some_and(|riscv| riscv.deprecated));

    // Word-addressed processors, test processors, and x86 real mode are left out.
    for language in [
        "PIC-16:LE:16:PIC-16",
        "CP1600:BE:16:default",
        "x86:LE:16:Real Mode",
    ] {
        assert!(
            targets
                .all()
                .iter()
                .all(|target| target.language() != language),
            "{language} is offered"
        );
    }
    assert!(
        targets
            .all()
            .iter()
            .all(|target| !target.id.starts_with("Toy:"))
    );
}

#[test]
#[ignore = "requires kirin-engine"]
fn raw_images_decode_decompile_and_keep_interpretations_separate() {
    use kirin_core::raw_image::RawImage;
    let engine = Engine::discover();
    let cancel = Cancellation::default();
    let targets = engine.raw_targets(&cancel).unwrap();
    // Each target is looked up by its ID in the catalog, not by its position.
    let presets = [
        ("x86:LE:64:default:gcc", None),
        ("x86:LE:32:default:gcc", None),
        ("AARCH64:LE:64:v8A:default", None),
        ("ARM:LE:32:v8:default", Some("arm")),
        ("ARM:LE:32:v8:default", Some("thumb")),
        ("MIPS:BE:32:default:default", None),
        ("MIPS:LE:32:default:default", None),
        ("PowerPC:BE:32:default:default", None),
        ("RISCV:LE:64:RV64GC:gcc", None),
    ]
    .map(|(target, isa)| {
        (
            targets.all()[targets.index(target).unwrap()].id.as_str(),
            isa,
        )
    });
    let dir = tempfile::tempdir().unwrap();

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
        let mut raw = RawImage::whole_file(
            presets[target].0,
            &Engine::image_identity(&input).unwrap(),
            0x4000,
            bytes.len() as u64,
        );
        raw.isa = presets[target].1.map(str::to_owned);
        let at = |entry| kirin_core::analysis::AnalysisOptions {
            entry: Some(entry),
            ..Default::default()
        };
        let analysis = engine
            .analyze_raw(&input, &raw, &at(0x4000), &cancel)
            .unwrap();
        assert_eq!(analysis.program.memory[0].bytes.as_ref(), bytes.as_slice());
        assert_eq!(analysis.program.functions[0].start, 0x4000);
        // Opening decodes nothing. Decoding starts from the entry later.
        assert!(analysis.program.instructions.is_empty());
        let code = engine
            .decompile(&input, &analysis.program, 0x4000, &cancel)
            .unwrap();
        assert!(
            code.code.contains("42") || code.code.contains("0x2a"),
            "{}",
            code.code
        );
        let (decoded, _) = decode_function(&input, &analysis.program, 0x4000, &cancel).unwrap();
        assert_eq!(decoded.instructions[0].address, 0x4000);
        let mut moved = raw.clone();
        moved.regions[0].address = 0x8000;
        let other = engine
            .analyze_raw(&input, &moved, &at(0x8000), &cancel)
            .unwrap();
        assert_ne!(other.program.image, analysis.program.image);
        assert_eq!(other.program.functions[0].start, 0x8000);
        std::fs::write(&input, vec![0; bytes.len()]).unwrap();
        assert!(
            engine
                .decompile(&input, &analysis.program, 0x4000, &cancel)
                .is_err()
        );
        assert!(Engine::raw_memory(&input, &raw).is_err());
    }
}

#[test]
#[ignore = "requires kirin-engine"]
fn raw_import_keeps_bytes_when_entry_is_not_decodable() {
    let input = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(input.path(), [0x0f]).unwrap();
    let raw = kirin_core::raw_image::RawImage::whole_file(
        "x86:LE:64:default:gcc",
        &Engine::image_identity(input.path()).unwrap(),
        0x4000,
        1,
    );
    let options = kirin_core::analysis::AnalysisOptions {
        entry: Some(0x4000),
        ..Default::default()
    };
    let analysis = Engine::discover()
        .analyze_raw(input.path(), &raw, &options, &Cancellation::default())
        .unwrap();
    assert_eq!(analysis.program.memory[0].bytes.as_ref(), [0x0f]);
    assert!(analysis.program.instructions.is_empty());
}

//
// MARK: User types
//

/// The engine accepts user types as declarations.
///
/// A prototype or a retype then makes the decompiler read fields by name.
#[test]
#[ignore = "requires kirin-engine and an x86-64 C toolchain"]
fn user_types_are_accepted_and_name_fields() {
    use kirin_core::{
        data::{DataLayout, Scalar},
        decompiler::{Annotation, Declined},
        types::*,
    };
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("kirin-types-{}-{unique}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let fixture = Fixture(dir);
    let source = fixture.0.join("walk.c");
    std::fs::write(
        &source,
        "struct Node { struct Node *next; long val; void (*visit)(struct Node *); unsigned flags; char name[8]; };\n\
         __attribute__((noinline)) long walk(struct Node *n) { long s = 0; while (n) { s += n->val; n = n->next; } return s; }\n\
         void _start(void) { walk(0); for (;;) {} }\n",
    )
    .unwrap();
    let binary = fixture.0.join("walk");
    assert!(
        Command::new("cc")
            .args(["-O1", "-nostdlib", "-no-pie", "-fno-stack-protector"])
            .arg(&source)
            .arg("-o")
            .arg(&binary)
            .status()
            .unwrap()
            .success()
    );
    let layout = DataLayout::default();
    let node = TypeId(1);
    let field = |offset, name: &str, ty| Field {
        offset,
        name: name.into(),
        ty,
        comment: String::new(),
        bits: None,
    };
    let mut table = TypeTable::default();
    table.insert(
        node,
        TypeDef {
            name: "Node".into(),
            kind: TypeKind::Struct {
                size: 0x28,
                fields: vec![
                    field(
                        0,
                        "next",
                        TypeExpr::Pointer(Box::new(TypeExpr::Named(node))),
                    ),
                    field(8, "val", TypeExpr::Scalar(Scalar::Signed(8))),
                    field(
                        0x10,
                        "visit",
                        TypeExpr::Pointer(Box::new(TypeExpr::Function(Box::new(Signature {
                            ret: TypeExpr::Void,
                            params: vec![Param {
                                name: String::new(),
                                ty: TypeExpr::Pointer(Box::new(TypeExpr::Named(node))),
                            }],
                            variadic: false,
                        })))),
                    ),
                    Field {
                        bits: Some(Bits { start: 0, width: 3 }),
                        ..field(0x18, "kind", TypeExpr::Named(TypeId(2)))
                    },
                    Field {
                        bits: Some(Bits { start: 3, width: 1 }),
                        ..field(0x18, "dirty", TypeExpr::Named(TypeId(2)))
                    },
                    field(0x1c, "name", TypeExpr::Array(Box::new(TypeExpr::Char), 8)),
                ],
            },
            comment: String::new(),
            provenance: Provenance::User,
        },
    );
    table.insert(
        TypeId(2),
        TypeDef {
            name: "Kind".into(),
            kind: TypeKind::Enum {
                size: 4,
                signed: false,
                flags: false,
                members: vec![EnumMember {
                    name: "LEAF".into(),
                    value: 1,
                    comment: String::new(),
                }],
            },
            comment: String::new(),
            provenance: Provenance::User,
        },
    );
    table.insert(
        TypeId(3),
        TypeDef {
            name: "node_t".into(),
            kind: TypeKind::Typedef(TypeExpr::Pointer(Box::new(TypeExpr::Named(node)))),
            comment: String::new(),
            provenance: Provenance::User,
        },
    );

    for (id, def) in table.iter() {
        assert_eq!(table.problems(id, def, layout), [], "{}", def.name);
    }
    let (types, _) =
        kirin_engine_protocol::EngineTypes::build(&table, &[TypeId(3)], layout, &|_| false);
    let mut annotations = Vec::new();
    let parameter = table.declare(&TypeExpr::Named(TypeId(3)), "n", Spelling::Engine);
    assert_eq!(parameter, "struct Node *n");
    let engine = Engine::discover();
    let cancel = Cancellation::default();
    let analysis = engine
        .analyze_with(&binary, None, &Default::default(), &cancel)
        .unwrap();
    let walk = analysis
        .program
        .functions
        .iter()
        .find(|f| f.name == "walk")
        .unwrap()
        .start;
    let mut with_prototype = annotations.clone();
    with_prototype.push(Annotation::Prototype {
        declaration: format!("long walk({parameter})"),
    });
    let code = engine
        .decompile_in(
            &binary,
            &analysis.program,
            walk,
            &types,
            &with_prototype,
            None,
            &cancel,
        )
        .unwrap();
    assert_eq!(code.rejected, [], "{}", code.code);
    assert!(code.code.contains("->next"), "{}", code.code);
    assert!(code.code.contains("->val"), "{}", code.code);
    assert!(
        !code.code.contains("typedef"),
        "preamble removed: {}",
        code.code
    );
    assert!(
        code.types.iter().any(|t| t.name == "Node"),
        "{:?}",
        code.types
    );

    // Retyping the parameter instead reaches the same fields.
    let plain = engine
        .decompile(&binary, &analysis.program, walk, &cancel)
        .unwrap();
    let argument = plain
        .variables
        .iter()
        .find(|v| v.kind == "arg")
        .map(|v| v.name.clone())
        .unwrap();
    let printed = if plain.code.contains(&format!(" {argument}")) {
        argument
    } else {
        "a0".into()
    };
    annotations.push(Annotation::Retype {
        selector: printed,
        declaration: "struct Node *".into(),
        advisory: false,
    });
    let retyped = engine
        .decompile_in(
            &binary,
            &analysis.program,
            walk,
            &types,
            &annotations,
            None,
            &cancel,
        )
        .unwrap();
    assert_eq!(retyped.rejected, [], "{}", retyped.code);
    assert!(retyped.code.contains("->val"), "{}", retyped.code);

    // A declaration the engine refuses is reported, not fatal.
    let mut refusing = types.clone();
    refusing
        .declarations
        .push("typedef no_such_t alias_t;".into());
    let refused = engine
        .decompile_in(
            &binary,
            &analysis.program,
            walk,
            &refusing,
            &[Annotation::Prototype {
                declaration: "alias_t walk(struct Node *n)".into(),
            }],
            None,
            &cancel,
        )
        .unwrap();
    assert!(
        refused
            .rejected
            .iter()
            .any(|r| r.subject == Declined::Type("alias_t".into())),
        "{:?}",
        refused.rejected
    );
}

//
// MARK: Archives
//

/// Builds a static library whose two members are both named `util.o`.
///
/// Returns the fixture with the files and the library path.
fn archive() -> (Fixture, PathBuf) {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("kirin-archive-{}-{unique}", std::process::id()));
    std::fs::create_dir_all(dir.join("a")).unwrap();
    std::fs::create_dir_all(dir.join("b")).unwrap();
    let fixture = Fixture(dir.clone());
    std::fs::write(
        dir.join("a/util.c"),
        "extern int puts(const char *);\nint counter = 7;\nint greet(int n) { puts(\"hello from util\"); return n + counter; }\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("b/util.c"),
        "int twice(int n) { return n * 2; }\nint big(int n) { return twice(n) + 1; }\n",
    )
    .unwrap();

    for part in ["a", "b"] {
        let status = Command::new("cc")
            .args(["-c", "-O1", "-fno-asynchronous-unwind-tables"])
            .arg(dir.join(part).join("util.c"))
            .arg("-o")
            .arg(dir.join(part).join("util.o"))
            .status()
            .unwrap();
        assert!(status.success());
    }
    let library = dir.join("libdemo.a");
    let status = Command::new("ar")
        .current_dir(&dir)
        .args(["q", "libdemo.a", "a/util.o", "b/util.o"])
        .status()
        .unwrap();
    assert!(status.success());

    (fixture, library)
}

#[test]
#[ignore = "requires kirin-engine and an x86-64 C toolchain"]
fn archive_members_load_in_the_engine_layout_with_relocated_bytes() {
    let (fixture, library) = archive();
    let engine = Engine::discover();
    let cancel = Cancellation::default();
    let members = engine.archive_members(&library, &cancel).unwrap();
    let selectors: Vec<_> = members.iter().map(|m| m.selector.as_str()).collect();
    assert_eq!(selectors, ["util.o#1", "util.o#2"]);
    assert!(members.iter().all(|m| m.object));

    let first = engine
        .analyze_with(&library, Some("util.o#1"), &Default::default(), &cancel)
        .unwrap();
    let program = &first.program;
    let member = program.member.as_ref().unwrap();
    assert_eq!(member.selector, "util.o#1");
    assert_eq!(
        program.source_identity(),
        Engine::image_identity(&library).unwrap()
    );
    assert_eq!(
        program.image,
        Engine::member_identity(&library, "util.o#1").unwrap()
    );
    let greet = program
        .functions
        .iter()
        .find(|f| f.name == "greet")
        .unwrap();

    // The engine places the external. Its name comes from the import.
    let puts = program
        .linkage
        .imports
        .iter()
        .find(|i| i.name == "puts")
        .unwrap();
    let target = puts.address.expect("external address");
    assert!(target > greet.end);

    // The call goes to the external through its relocated displacement.
    let mut decoded = program.clone();
    engine
        .decode_ranges(
            &library,
            &mut decoded,
            std::slice::from_ref(&(greet.start..greet.end)),
            &cancel,
        )
        .unwrap();
    let calls: Vec<_> = decoded
        .instructions
        .iter()
        .filter(|i| &*i.mnemonic == "CALL")
        .map(|i| i.target)
        .collect();
    assert!(calls.contains(&Some(target)), "{calls:x?}");

    // Data symbols and exports are placed within their sections.
    assert!(program.evidence.symbols.iter().any(|s| s.name == "counter"));
    assert!(
        program
            .linkage
            .exports
            .iter()
            .any(|e| e.name == "greet" && e.address == greet.start)
    );

    // Decompiling goes through the member.
    let code = engine
        .decompile(&library, program, greet.start, &cancel)
        .unwrap();
    assert!(code.code.contains("puts"), "{}", code.code);

    // Memory rebuilt from the file matches the program's memory.
    let memory = Engine::loaded_memory(&library, program).unwrap();
    assert_eq!(memory.len(), program.memory.len());

    for (a, b) in memory.iter().zip(&program.memory) {
        assert_eq!((a.start, &a.bytes[..]), (b.start, &b.bytes[..]));
    }

    let second = engine
        .analyze_with(&library, Some("util.o#2"), &Default::default(), &cancel)
        .unwrap();
    assert_ne!(second.program.image, program.image);
    assert!(second.program.functions.iter().any(|f| f.name == "twice"));
    assert!(
        engine
            .analyze_with(&library, Some("util.o"), &Default::default(), &cancel)
            .is_err()
    );

    // A plain object file loads the same way.
    let object = engine
        .analyze_with(
            &fixture.0.join("b/util.o"),
            None,
            &Default::default(),
            &cancel,
        )
        .unwrap();
    assert!(object.program.member.is_none());
    assert!(object.program.functions.iter().any(|f| f.name == "big"));

    // Opening an archive without a member selector fails. `archive_members` lists the members.
    assert!(
        engine
            .analyze_with(&library, None, &Default::default(), &cancel)
            .is_err()
    );
}

//
// MARK: Function boundaries
//

#[test]
#[ignore = "requires kirin-engine and an x86-64 C toolchain"]
fn alignment_padding_after_a_function_belongs_to_no_function() {
    let fixture = fixture();
    let source = fixture.0.join("padded.S");
    std::fs::write(
        &source,
        ".text\n.global _start\n.type _start,@function\n_start:\n call helper\n add $1,%eax\n ret\n.size _start,.-_start\n.p2align 5\n.global helper\n.type helper,@function\nhelper:\n mov $42,%eax\n ret\n.size helper,.-helper\n.p2align 5\n.global table\n.type table,@function\ntable:\n ret\n.quad 0\n.size table,.-table\n.p2align 5\n.global last\n.type last,@function\nlast:\n ret\n.size last,.-last\n",
    )
    .unwrap();
    let binary = fixture.0.join("padded");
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
    let engine = Engine::discover();
    let mut program = engine
        .analyze_with(&binary, None, &Default::default(), &Cancellation::default())
        .unwrap()
        .program;
    let start = |program: &kirin_core::program::Program, name: &str| {
        program
            .functions
            .iter()
            .find(|f| f.name == name)
            .unwrap()
            .start
    };
    for name in ["_start", "helper", "table"] {
        let address = start(&program, name);
        program = decode_function(&binary, &program, address, &Cancellation::default())
            .unwrap()
            .0;
    }
    // Each function ends after its last reachable instruction. The alignment filler up to the
    // next function is decoded, but it is not part of any function.
    for (name, next) in [("_start", "helper"), ("helper", "table")] {
        let function = program.function_at(start(&program, name)).unwrap();
        let last = program
            .instructions
            .iter()
            .rev()
            .find(|i| i.address < function.end)
            .unwrap();
        assert!(
            last.mnemonic.eq_ignore_ascii_case("ret"),
            "{name} ends at {}",
            last.mnemonic
        );
        let padding: Vec<_> = program
            .instructions
            .iter()
            .filter(|i| function.end <= i.address && i.address < start(&program, next))
            .collect();
        assert!(!padding.is_empty(), "{name} is followed by padding");
        assert!(
            padding
                .iter()
                .all(|i| i.filler && program.function_at(i.address).is_none())
        );
        // The filler instructions run unbroken from the end of the function to the next one.
        let covered = padding.iter().try_fold(function.end, |at, i| {
            (i.address == at).then(|| at + i.bytes.len() as u64)
        });
        assert_eq!(covered, Some(start(&program, next)));
    }

    // Data after the reachable code is part of the function. The function extends to the next one.
    let table = program.function_at(start(&program, "table")).unwrap();
    assert_eq!(table.end, start(&program, "last"));
}

#[test]
#[ignore = "requires kirin-engine and an x86-64 C toolchain"]
fn alignment_padding_that_no_flow_reaches_has_no_block() {
    let fixture = fixture();
    let source = fixture.0.join("aligned-loop.S");
    std::fs::write(
        &source,
        ".text\n.global _start\n.type _start,@function\n_start:\n xor %ecx,%ecx\n jmp check\n.p2align 4\nspin:\n inc %ecx\ncheck:\n cmp $10,%ecx\n jl spin\n mov %ecx,%eax\n ret\n.size _start,.-_start\n",
    )
    .unwrap();
    let binary = fixture.0.join("aligned-loop");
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
    let engine = Engine::discover();
    let program = engine
        .analyze_with(&binary, None, &Default::default(), &Cancellation::default())
        .unwrap()
        .program;
    let entry = program
        .functions
        .iter()
        .find(|f| f.name == "_start")
        .unwrap()
        .start;
    let program = decode_function(&binary, &program, entry, &Cancellation::default())
        .unwrap()
        .0;
    let function = program.function_at(entry).unwrap();

    // The padding between the jump and the loop head is decoded as filler.
    let jump_end = program
        .instructions
        .iter()
        .find(|i| i.address >= entry && i.mnemonic.eq_ignore_ascii_case("jmp"))
        .map(|i| i.address + i.bytes.len() as u64)
        .unwrap();
    let padding = program
        .instructions
        .iter()
        .find(|i| i.address == jump_end)
        .unwrap();
    assert!(padding.filler);

    // The graph has no block for them, and every block but the entry is an edge target.
    assert!(!function.blocks.is_empty());
    assert!(
        function
            .blocks
            .iter()
            .all(|b| !(b.start <= jump_end && jump_end < b.end))
    );
    for block in &function.blocks {
        assert!(
            block.start == entry
                || function
                    .blocks
                    .iter()
                    .any(|b| b.edges.iter().any(|e| e.destination == block.start)),
            "block at {:#x} is unreached",
            block.start
        );
    }
}

#[test]
#[ignore = "requires kirin-engine and an x86-64 C toolchain"]
fn an_import_thunk_ends_at_its_jump_through_the_slot() {
    let fixture = fixture();
    let source = fixture.0.join("thunk.c");
    std::fs::write(
        &source,
        "#include <stdlib.h>\nint main(void) { return getenv(\"KIRIN\") != 0; }\n",
    )
    .unwrap();
    let binary = fixture.0.join("thunk");

    // With `-z ibtplt`, each thunk is `endbr64; jmp [slot]`. Alignment filler follows each thunk.
    assert!(
        Command::new("cc")
            .args(["-O1", "-fPIE", "-pie", "-fcf-protection=full"])
            .arg("-Wl,-z,now,-z,ibtplt")
            .arg(&source)
            .arg("-o")
            .arg(&binary)
            .status()
            .unwrap()
            .success()
    );
    let engine = Engine::discover();
    let program = engine
        .analyze_with(&binary, None, &Default::default(), &Cancellation::default())
        .unwrap()
        .program;
    let thunk = program
        .functions
        .iter()
        .find(|f| f.name == "getenv")
        .unwrap()
        .start;
    let (program, _) = decode_function(&binary, &program, thunk, &Cancellation::default()).unwrap();
    let function = program.function_at(thunk).unwrap();
    let jump = program
        .instructions
        .iter()
        .find(|i| i.address >= thunk && i.mnemonic.eq_ignore_ascii_case("jmp"))
        .unwrap();
    assert_eq!(function.end, jump.address + jump.bytes.len() as u64);
    assert!(!function.blocks.is_empty());
    let filler = program
        .instructions
        .iter()
        .find(|i| i.address == function.end)
        .unwrap();
    assert!(filler.filler);
    assert!(program.function_at(filler.address).is_none());
}

#[test]
#[ignore = "requires kirin-engine and arm-none-eabi-gcc"]
fn thumb_firmware_enters_at_an_even_address_and_decodes_past_many_literal_pools() {
    let fixture = fixture();
    let source = fixture.0.join("pools.S");

    // Each pool is a word that does not decode. Such a word ends a linear run. The pools split
    // the function into many runs, so decoding has to continue past each one.
    let mut assembly = String::from(
        ".syntax unified\n.thumb\n.text\n.global pools\n.type pools, %function\n.thumb_func\npools:\n",
    );
    for pool in 0..24 {
        assembly += &format!(
            "    b.w .Lpast{pool}\n    .p2align 2\n    .word 0xffffffff\n.Lpast{pool}:\n    adds r0, r0, #1\n"
        );
    }
    assembly += "    bx lr\n.size pools, .-pools\n.global entry\n.type entry, %function\n.thumb_func\nentry:\n    bl pools\n1:  b 1b\n.size entry, .-entry\n";
    std::fs::write(&source, assembly).unwrap();
    let binary = fixture.0.join("pools.elf");
    assert!(
        Command::new("arm-none-eabi-gcc")
            .args(["-mthumb", "-mcpu=cortex-m4", "-nostdlib", "-Wl,-e,entry"])
            .arg(&source)
            .arg("-o")
            .arg(&binary)
            .status()
            .unwrap()
            .success()
    );
    let engine = Engine::discover();
    let analysis = engine
        .analyze_with(&binary, None, &Default::default(), &Cancellation::default())
        .unwrap();
    let start = |name: &str| {
        analysis
            .program
            .functions
            .iter()
            .find(|f| f.name == name)
            .unwrap()
            .start
    };

    // The ELF entry has the Thumb bit set, like a Thumb function symbol. The entry in the program
    // is stored without that bit.
    assert_eq!(analysis.program.entry, start("entry"));

    let pools = start("pools");
    let (program, _) =
        decode_function(&binary, &analysis.program, pools, &Cancellation::default()).unwrap();
    let function = program.function_at(pools).unwrap();
    let ret = program
        .instructions
        .iter()
        .find(|i| i.address >= pools && &*i.mnemonic == "bx")
        .unwrap();
    assert!(
        function
            .blocks
            .iter()
            .any(|b| b.start <= ret.address && ret.address < b.end),
        "flow did not reach the return past the pools"
    );
}

#[test]
#[ignore = "requires kirin-engine and an x86-64 C toolchain"]
fn a_wrapper_around_an_import_that_never_returns_never_returns() {
    let fixture = fixture();
    let source = fixture.0.join("die.c");
    std::fs::write(
        &source,
        r#"#include <stdio.h>
#include <stdlib.h>
__attribute__((noinline)) void die(const char *message) {
    fputs(message, stderr);
    exit(2);
}
int main(int argc, char **argv) {
    if (argc > 3) die("too many");
    return argc;
}
"#,
    )
    .unwrap();
    let binary = fixture.0.join("die");

    // The header declares `exit` as `noreturn`. The compiler therefore emits no `ret` after the
    // call, and `die` ends at its call to `exit`. Only the import marks `exit` as noreturn.
    assert!(
        Command::new("cc")
            .args(["-O1", "-fPIE", "-pie", "-fno-builtin"])
            .arg(&source)
            .arg("-o")
            .arg(&binary)
            .status()
            .unwrap()
            .success()
    );
    let engine = Engine::discover();
    let program = engine
        .analyze_with(&binary, None, &Default::default(), &Cancellation::default())
        .unwrap()
        .program;
    let function = |program: &kirin_core::program::Program, name: &str| {
        program
            .functions
            .iter()
            .find(|f| f.name == name)
            .unwrap()
            .clone()
    };
    assert!(function(&program, "exit").noreturn);

    let die = function(&program, "die").start;
    let (program, _) = decode_function(&binary, &program, die, &Cancellation::default()).unwrap();
    assert!(function(&program, "die").noreturn);
}

#[test]
#[ignore = "requires kirin-engine and an x86-64 C toolchain"]
fn a_cold_fragment_entered_at_several_points_is_one_function() {
    use object::{Object, ObjectSymbol};
    let fixture = fixture();
    let source = fixture.0.join("cold.c");
    std::fs::write(
        &source,
        r#"#include <stdio.h>
__attribute__((cold, noinline)) void warn(const char *w, int v) { fprintf(stderr, "%s %d\n", w, v); }
__attribute__((noinline)) int work(int a, int b, int c) {
    int x = a;
    if (a < 0) { warn("a", a); printf("a fixed %d %d\n", a, b); x = -a; }
    x *= 3;
    if (b < 0) { warn("b", b); printf("b fixed %d %d\n", b, c); x += -b; }
    x += 5;
    if (c < 0) { warn("c", c); printf("c fixed %d %d\n", c, a); x += -c; }
    return x;
}
int main(int argc, char **argv) { return work(argc, argc - 1, argc - 2); }
"#,
    )
    .unwrap();
    let binary = fixture.0.join("cold");
    assert!(
        Command::new("cc")
            .args(["-O2", "-no-pie"])
            .arg(&source)
            .arg("-o")
            .arg(&binary)
            .status()
            .unwrap()
            .success()
    );
    let bytes = std::fs::read(&binary).unwrap();
    let cold = object::File::parse(&*bytes)
        .unwrap()
        .symbols()
        .find(|s| s.name() == Ok("work.cold"))
        .expect("GCC places the error paths in work.cold")
        .address();

    // In the stripped binary, no function starts inside the fragment. Each jump into it is kept as
    // an inner entry of the fragment.
    assert!(
        Command::new("strip")
            .arg(&binary)
            .status()
            .unwrap()
            .success()
    );
    let program = Engine::discover()
        .analyze_with(&binary, None, &Default::default(), &Cancellation::default())
        .unwrap()
        .program;
    let fragment = program.function_at(cold).unwrap();
    assert_eq!(fragment.start, cold);
    let inside: Vec<u64> = program
        .functions
        .iter()
        .map(|f| f.start)
        .filter(|start| (fragment.start + 1..fragment.end).contains(start))
        .collect();
    assert!(inside.is_empty(), "{inside:x?}");
    assert!(
        program
            .inner_entries
            .iter()
            .any(|entry| (fragment.start + 1..fragment.end).contains(entry))
    );
}

//
// MARK: Relocations
//

#[test]
#[ignore = "requires kirin-engine and an x86-64 C toolchain"]
fn an_object_without_functions_still_has_its_relocations_applied() {
    let fixture = fixture();
    let source = fixture.0.join("bare.S");
    std::fs::write(
        &source,
        ".text\nspin: nop\n jmp spin\n.data\npointer: .quad spin\n",
    )
    .unwrap();
    let object = fixture.0.join("bare.o");
    assert!(
        Command::new("cc")
            .arg("-c")
            .arg(&source)
            .arg("-o")
            .arg(&object)
            .status()
            .unwrap()
            .success()
    );

    // Discovery finds no function among untyped labels, but the pointer is still relocated.
    let program = Engine::discover()
        .analyze_with(&object, None, &Default::default(), &Cancellation::default())
        .unwrap()
        .program;
    assert!(!program.object_sections.is_empty());
    let label = |name: &str| {
        program
            .labels
            .iter()
            .find(|(_, label)| label.as_str() == name)
            .map(|(address, _)| *address)
            .unwrap()
    };
    let (spin, pointer) = (label("spin"), label("pointer"));
    let word = |memory: &[kirin_core::program::MemoryBlock]| {
        let block = memory
            .iter()
            .find(|b| b.start <= pointer && pointer + 8 <= b.start + b.bytes.len() as u64)
            .unwrap();
        let at = (pointer - block.start) as usize;
        u64::from_le_bytes(block.bytes[at..at + 8].try_into().unwrap())
    };
    assert_eq!(word(&program.memory), spin);

    // `Engine::loaded_memory` rebuilds memory from the file without an engine run. A cached
    // analysis relies on that.
    assert_eq!(
        word(&Engine::loaded_memory(&object, &program).unwrap()),
        spin
    );
}

#[test]
#[ignore = "requires kirin-engine and an x86-64 C toolchain"]
fn an_object_reads_external_data_where_the_engine_placed_it() {
    let fixture = fixture();
    let source = fixture.0.join("counter.c");
    std::fs::write(
        &source,
        "extern int counter;\nint read_counter(void) { return counter; }\n",
    )
    .unwrap();
    let object = fixture.0.join("counter.o");
    assert!(
        Command::new("cc")
            .args(["-c", "-O1", "-fno-pic"])
            .arg(&source)
            .arg("-o")
            .arg(&object)
            .status()
            .unwrap()
            .success()
    );
    let program = Engine::discover()
        .analyze_with(&object, None, &Default::default(), &Cancellation::default())
        .unwrap()
        .program;

    // `counter` is referenced only by a relocation. The relocated load reads the import's address,
    // and that address lies inside the region of external symbols.
    let counter = program
        .linkage
        .imports
        .iter()
        .find(|import| import.name == "counter")
        .and_then(|import| import.address)
        .expect("the referenced external has an address");
    assert!(
        program
            .regions
            .iter()
            .any(|region| region.name == "External symbols" && region.contains(counter))
    );
    assert!(
        program
            .instructions
            .iter()
            .any(|i| i.memory_references.iter().any(|r| r.address == counter)),
        "the load reads {counter:#x}"
    );
}

#[test]
#[ignore = "requires kirin-engine"]
fn mach_o_chained_fixups_load_as_pointers() {
    let binary = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/macho-chained-fixups-arm64");
    let program = Engine::discover()
        .analyze_with(&binary, None, &Default::default(), &Cancellation::default())
        .unwrap()
        .program;
    let word = |address: u64| {
        let bytes = program.bytes(address..address + 8).unwrap();
        u64::from_le_bytes(bytes[..].try_into().unwrap())
    };

    // The file contains chained fixup entries, and memory contains the pointers they resolve to.
    assert_eq!(word(0x1_0000_4000), 0x1_0000_0440);
    assert_eq!(word(0x1_0000_4008), 0x1_0000_03c8);
    assert!(program.evidence.relocated);
    assert_eq!(program.evidence.pointers, [0x1_0000_4000, 0x1_0000_4008]);
}

#[test]
#[ignore = "requires kirin-engine and an x86-64 C toolchain"]
fn memory_holds_relocated_pointers_that_the_file_leaves_zero() {
    use object::{Object, ObjectSegment, ObjectSymbol};
    let fixture = fixture();
    let source = fixture.0.join("pointer.c");
    std::fs::write(
        &source,
        "static int target(void) { return 1; }\nint (*volatile ptr)(void) = target;\nint main(void) { return ptr(); }\n",
    )
    .unwrap();
    let binary = fixture.0.join("pointer");
    assert!(
        Command::new("cc")
            .args(["-O1", "-fPIE", "-pie"])
            .arg("-Wl,-z,nopack-relative-relocs")
            .arg(&source)
            .arg("-o")
            .arg(&binary)
            .status()
            .unwrap()
            .success()
    );

    // The linker here also writes the `RELATIVE` target into the file. The assertion below checks
    // that. The test zeroes that slot. The relocation is then the only source of the target.
    let mut bytes = std::fs::read(&binary).unwrap();
    let (pointer, target, offset) = {
        let file = object::File::parse(&*bytes).unwrap();
        let address = |name: &str| {
            file.symbols()
                .find(|s| s.name() == Ok(name))
                .unwrap()
                .address()
        };
        let pointer = address("ptr");
        let offset = file
            .segments()
            .find_map(|segment| {
                let (start, size) = segment.file_range();
                let address = segment.address();
                (address <= pointer && pointer + 8 <= address + size)
                    .then(|| start + (pointer - address))
            })
            .unwrap();
        (pointer, address("target"), offset as usize)
    };
    assert_eq!(bytes[offset..offset + 8], target.to_le_bytes());
    bytes[offset..offset + 8].fill(0);
    std::fs::write(&binary, &bytes).unwrap();

    let engine = Engine::discover();
    let program = engine
        .analyze_with(&binary, None, &Default::default(), &Cancellation::default())
        .unwrap()
        .program;
    let read = |memory: &[kirin_core::program::MemoryBlock]| {
        let block = memory
            .iter()
            .find(|b| b.start <= pointer && pointer + 8 <= b.start + b.bytes.len() as u64)
            .unwrap();
        let at = (pointer - block.start) as usize;
        u64::from_le_bytes(block.bytes[at..at + 8].try_into().unwrap())
    };
    assert_eq!(read(&program.memory), target);

    // Rebuilding memory from the file also yields the pointer.
    assert_eq!(
        read(&Engine::loaded_memory(&binary, &program).unwrap()),
        target
    );
}

//
// MARK: Symbols
//

/// Hand-written assembly has only untyped labels. The engine therefore discovers no functions.
///
/// The object still opens. Its first label is decoded along its flow, even though no function
/// starts there. The external called from that label is placed where the call reaches it.
#[test]
#[ignore = "requires kirin-engine and an x86 assembler (cc)"]
fn object_without_function_symbols_decodes_its_first_label() {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("kirin-labels-{}-{unique}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let fixture = Fixture(dir);
    let source = fixture.0.join("code.s");
    std::fs::write(
        &source,
        ".text\ncode:\n push %ebp\n mov %esp, %ebp\n push $message\n call printf\n add $4, %esp\n leave\n ret\nmessage:\n .asciz \"hello from a label\\n\"\n",
    )
    .unwrap();
    let object = fixture.0.join("code.o");
    assert!(
        Command::new("cc")
            .args(["-m32", "-c"])
            .arg(&source)
            .arg("-o")
            .arg(&object)
            .status()
            .unwrap()
            .success()
    );
    let analysis = Engine::discover()
        .analyze_with(&object, None, &Default::default(), &Cancellation::default())
        .unwrap();

    // Neither label has a function symbol, so both remain labels. The code at the first label is
    // decoded along its flow without starting a function. The second label is on a string that
    // the flow never reaches.
    let program = &analysis.program;
    assert!(program.functions.is_empty());
    let labels: Vec<_> = program
        .labels
        .iter()
        .map(|(address, name)| (*address, name.as_str()))
        .collect();
    assert_eq!(labels, [(0x400000, "code"), (0x400012, "message")]);
    assert_eq!(program.instructions.first().unwrap().address, 0x400000);
    let last = program.instructions.last().unwrap();
    assert_eq!(
        last.address + last.bytes.len() as u64,
        0x400012,
        "only code"
    );

    // The object's code refers to its data by the absolute address that the engine assigns. Its
    // call reaches the external at the address where the engine placed it.
    assert!(!program.object_sections.is_empty());
    assert!(program.instructions.iter().any(|i| {
        i.memory_references
            .iter()
            .any(|r| r.address == 0x400012 && r.kind == kirin_core::program::ReferenceKind::Address)
    }));
    let printf = program
        .linkage
        .imports
        .iter()
        .find(|import| import.name == "printf")
        .and_then(|import| import.address)
        .unwrap();
    let call = program
        .instructions
        .iter()
        .find(|i| {
            i.reference_kind == kirin_core::program::ReferenceKind::Call && i.target.is_some()
        })
        .unwrap();
    assert_eq!(call.target, Some(printf));
}

#[test]
#[ignore = "requires kirin-engine and an x86-64 C++ toolchain"]
fn linkage_names_read_as_the_engine_names_functions() {
    let fixture = fixture();
    let source = fixture.0.join("lib.cc");
    std::fs::write(
        &source,
        "namespace ext { void ping(); }\n\
         namespace app { int answer(int x) { ext::ping(); return x + 1; } int counter = 3; }\n\
         extern \"C\" int plain(void) { return 2; }\n",
    )
    .unwrap();
    let library = fixture.0.join("lib.so");
    assert!(
        Command::new("c++")
            .args(["-shared", "-fPIC", "-O1"])
            .arg(&source)
            .arg("-o")
            .arg(&library)
            .status()
            .unwrap()
            .success()
    );
    let program = Engine::discover()
        .load(&library, None, &Cancellation::default())
        .unwrap()
        .program;
    let linkage = &program.linkage;
    assert!(linkage.notes.is_empty(), "{:?}", linkage.notes);
    let import = linkage
        .imports
        .iter()
        .find(|import| import.name == "_ZN3ext4pingEv")
        .unwrap();
    assert_eq!(import.display(), "ext::ping");
    let export = |name: &str| {
        linkage
            .exports
            .iter()
            .find(|export| export.name == name)
            .unwrap()
    };
    assert_eq!(export("_ZN3app6answerEi").display(), "app::answer");

    // A plain C name has no demangled form. Its `demangled` field is `None`.
    assert_eq!(export("plain").demangled, None);

    // Loader labels are demangled too. The label of a global therefore comes from its demangled
    // symbol.
    let counter = export("_ZN3app7counterE").address;
    assert_eq!(
        program.labels.get(&counter).map(String::as_str),
        Some("app::counter")
    );
}
