//! Tests that compare two ways of decompiling with C debug info.
//!
//! In one, Kirin passes its reading of the debug info (`Program::debug`) to the decompiler as
//! directives. In the other, the engine reads the same debug info itself.
//!
//! The comparison covers every function of `fixtures/debug_parity*.c`, built several ways. The test
//! writes a report for each build to `target/debug-parity/` that lists the functions whose output
//! differs. The test fails when Kirin loses something (e.g. a directive that the engine refuses or
//! a function that no longer decompiles).
//!
//! Setting `KIRIN_PARITY_INPUT=PATH` adds one more binary to the comparison.

#![cfg(all(target_os = "linux", target_arch = "x86_64"))]
use kirin_analysis::{Cancellation, Engine};
use kirin_app::decompile::DecompileRequest;
use kirin_app::knowledge::action::Action;
use std::{
    path::{Path, PathBuf},
    process::Command,
};

//
// MARK: Builds
//

const LINK: &str = "ENTRY(_start)
SECTIONS {
  . = 0x10000;
  .text : { *(.text.entry) *(.text .text.*) }
  .rodata : { *(.rodata .rodata.* .srodata*) }
  .data : { *(.data .data.* .sdata*) }
  .bss : { *(.bss .bss.* .sbss* COMMON) }
  /DISCARD/ : { *(.eh_frame*) *(.ARM.exidx*) *(.comment) *(.note*) *(.MIPS.abiflags) *(.reginfo) *(.got*) }
}
";

fn fixtures() -> [PathBuf; 2] {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    [dir.join("debug_parity.c"), dir.join("debug_parity_2.c")]
}

fn rust_lld() -> Option<PathBuf> {
    let sysroot = Command::new("rustc")
        .args(["--print", "sysroot"])
        .output()
        .ok()?;
    let sysroot = String::from_utf8(sysroot.stdout).ok()?;
    std::fs::read_dir(Path::new(sysroot.trim()).join("lib/rustlib"))
        .ok()?
        .filter_map(Result::ok)
        .map(|entry| entry.path().join("bin/rust-lld"))
        .find(|path| path.exists())
}

fn run(command: &mut Command) -> bool {
    command
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

/// Returns each build of the fixtures that this machine can make.
fn builds(dir: &Path) -> Vec<(String, PathBuf)> {
    let [first, second] = fixtures();
    let mut out = Vec::new();
    let common = ["-g", "-fno-stack-protector", "-nostdlib", "-no-pie", "-w"];

    for (name, flags) in [
        ("gcc-x86_64-O0", vec!["-O0"]),
        ("gcc-x86_64-O2", vec!["-O2"]),
        ("gcc-i386-O1", vec!["-O1", "-m32"]),
    ] {
        let binary = dir.join(name);
        if run(Command::new("gcc")
            .args(common)
            .args(&flags)
            .arg(&first)
            .arg(&second)
            .arg("-o")
            .arg(&binary))
        {
            out.push((name.into(), binary));
        }
    }

    let object = dir.join("gcc-x86_64-O1.o");

    if run(Command::new("gcc")
        .args(["-g", "-O1", "-fno-stack-protector", "-w", "-c"])
        .arg(&first)
        .arg("-o")
        .arg(&object))
    {
        out.push(("gcc-x86_64-O1.o".into(), object));
    }

    let Some(lld) = rust_lld() else {
        return out;
    };
    let script = dir.join("link.ld");
    std::fs::write(&script, LINK).unwrap();

    for (name, target) in [
        // Every target uses hard float, because soft float needs a runtime that this link does not
        // have.
        (
            "clang-thumb-O1",
            vec![
                "--target=armv7a-none-eabihf",
                "-mthumb",
                "-mfpu=vfpv3-d16",
                "-mfloat-abi=hard",
            ],
        ),
        ("clang-aarch64-O1", vec!["--target=aarch64-none-elf"]),
        (
            "clang-mipsbe-O1",
            vec!["--target=mips-unknown-none-elf", "-mno-abicalls", "-G0"],
        ),
        (
            "clang-rv64-O1",
            vec![
                "--target=riscv64-unknown-elf",
                "-march=rv64gc",
                "-mabi=lp64d",
                "-mno-relax",
            ],
        ),
    ] {
        let objects: Vec<PathBuf> = [&first, &second]
            .iter()
            .enumerate()
            .map(|(i, _)| dir.join(format!("{name}-{i}.o")))
            .collect();
        let compiled = [&first, &second]
            .iter()
            .zip(&objects)
            .all(|(source, object)| {
                run(Command::new("clang")
                    .args([
                        "-g",
                        "-O1",
                        "-ffreestanding",
                        "-fno-pic",
                        "-fno-builtin",
                        "-nostdlib",
                        "-w",
                    ])
                    .args(["-fno-asynchronous-unwind-tables", "-fno-unwind-tables"])
                    .args(&target)
                    .arg("-c")
                    .arg(source)
                    .arg("-o")
                    .arg(object))
            });
        let binary = dir.join(name);
        if compiled
            && run(Command::new(&lld)
                .args(["-flavor", "gnu", "--no-pie", "-static", "-T"])
                .arg(&script)
                .args(&objects)
                .arg("-o")
                .arg(&binary))
        {
            out.push((name.into(), binary));
        }
    }

    // PE programs with a PDB are built by clang-cl and linked by rust-lld in its link.exe mode.
    let stub = dir.join("fltused.c");
    std::fs::write(&stub, "int _fltused = 0;\n").unwrap();

    for (name, target) in [
        ("clang-cl-x86_64-O1", "--target=x86_64-pc-windows-msvc"),
        ("clang-cl-i686-O1", "--target=i686-pc-windows-msvc"),
    ] {
        let objects: Vec<PathBuf> = (0..3)
            .map(|i| dir.join(format!("{name}-{i}.obj")))
            .collect();
        let compiled = [&first, &second, &stub]
            .iter()
            .zip(&objects)
            .all(|(source, object)| {
                run(Command::new("clang-cl")
                    .args([target, "/Z7", "/O1", "/GS-", "/w", "/c"])
                    .arg(source)
                    .arg(format!("/Fo{}", object.display())))
            });
        let binary = dir.join(format!("{name}.exe"));
        if compiled
            && run(Command::new(&lld)
                // i686 decorates C names with a leading underscore that the linker adds itself.
                .args(["-flavor", "link", "/nologo", "/debug", "/entry:_start"])
                .args(["/subsystem:console", "/nodefaultlib", "/safeseh:no"])
                .arg(format!("/out:{}", binary.display()))
                .arg(format!(
                    "/pdb:{}",
                    dir.join(format!("{name}.pdb")).display()
                ))
                .args(&objects))
        {
            out.push((name.into(), binary));
        }
    }

    out
}

//
// MARK: Comparison
//

#[derive(Default, Debug)]
struct Tally {
    functions: usize,
    identical: usize,
    different: usize,

    /// Functions that decompile from the engine's reading but not from Kirin's directives.
    lost: Vec<String>,

    /// Directives from Kirin's debug info that the engine declined to apply.
    refused: Vec<String>,
}

fn compare(name: &str, binary: &Path, report: &Path) -> Tally {
    let cancel = Cancellation::default();
    let opened = Engine::discover()
        .analyze_with(binary, None, &Default::default(), &cancel)
        .unwrap();
    // Functions are decompiled after background decoding has decoded them, as in the app.
    let background = kirin_app::analysis::decode::background::BackgroundAnalysis::default();
    let mut shared = std::sync::Arc::new(opened.program);
    while !background.idle() {
        let batch = background
            .run_batch(
                binary,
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
    let mut program = std::sync::Arc::unwrap_or_clone(shared);
    program.debug = std::sync::Arc::new(kirin_app::types::debug::layer(&program, binary).unwrap());
    let program = program;
    assert!(
        program.debug.from_kirin(),
        "{name}: expected C debug info, got {:?}",
        program.debug.engine_language
    );

    let mut engine_reads = program.clone();
    engine_reads.debug = Default::default();
    let mut tally = Tally::default();
    let mut text = format!(
        "{name}: {} debug types, {} signatures, {} globals\n\n",
        program.debug.types.len(),
        program.debug.functions.len(),
        program.debug.globals.len()
    );
    let request = DecompileRequest::default();
    let project = report.with_extension("kirin");
    let _ = std::fs::remove_file(&project);
    let knowledge =
        kirin_app::knowledge::Knowledge::load_at(&program, Some(binary), project.clone()).unwrap();

    for function in &program.functions {
        if !program.debug.functions.contains_key(&function.start) {
            continue;
        }
        tally.functions += 1;
        let old = Engine::discover().decompile_in(
            binary,
            &engine_reads,
            function.start,
            &Default::default(),
            &[],
            None,
            &cancel,
        );
        let new = request
            .run_with_knowledge(binary, &program, function.start, Some(&knowledge))
            .map(|output| output.display);
        match (old, new) {
            (Ok(old), Ok(new)) => {
                for rejection in &new.rejected {
                    tally.refused.push(format!(
                        "{} {:?}: {}",
                        function.name, rejection.subject, rejection.detail
                    ));
                }
                if old.code == new.code {
                    tally.identical += 1;
                } else {
                    tally.different += 1;
                    text.push_str(&format!(
                        "=== {} 0x{:x}\n--- engine reads DWARF\n{}\n--- Kirin's directives\n{}\n\n",
                        function.name, function.start, old.code, new.code
                    ));
                }
            }
            (Ok(_), Err(error)) => tally.lost.push(format!("{}: {error}", function.name)),
            (Err(_), _) => {}
        }
    }

    let _ = std::fs::remove_file(&project);
    text.push_str(&format!("{tally:#?}\n"));
    std::fs::write(report, text).unwrap();

    tally
}

//
// MARK: Parity
//

#[test]
#[ignore = "requires kirin-engine, gcc and clang; decompiles every fixture function twice"]
fn kirins_debug_info_reads_as_well_as_the_engines() {
    let dir = std::env::temp_dir().join(format!("kirin-debug-parity-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let reports = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/debug-parity");
    std::fs::create_dir_all(&reports).unwrap();
    let mut inputs = builds(&dir);
    assert!(!inputs.is_empty(), "no fixture could be built");

    if let Ok(extra) = std::env::var("KIRIN_PARITY_INPUT") {
        let path = PathBuf::from(extra);
        inputs.push((
            path.file_name().unwrap().to_string_lossy().into_owned(),
            path,
        ));
    }

    let mut failures = Vec::new();

    for (name, binary) in &inputs {
        let tally = compare(name, binary, &reports.join(format!("{name}.txt")));
        println!(
            "{name}: {} functions, {} identical, {} different, {} lost, {} refused",
            tally.functions,
            tally.identical,
            tally.different,
            tally.lost.len(),
            tally.refused.len()
        );
        if tally.functions == 0 {
            failures.push(format!("{name}: no function has a debug signature"));
        }
        failures.extend(tally.lost.iter().map(|l| format!("{name}: lost {l}")));
        failures.extend(tally.refused.iter().map(|r| format!("{name}: refused {r}")));
    }

    let _ = std::fs::remove_dir_all(&dir);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Debug info in a language that Kirin's C model cannot express is left to the engine.
///
/// Its types are listed but cannot be edited. The names in the decompiled output still come
/// from the engine's reading of the debug info.
#[test]
#[ignore = "requires kirin-engine and g++ or rustc"]
fn other_languages_debug_info_is_the_engines() {
    let dir = std::env::temp_dir().join(format!("kirin-debug-engine-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let cpp = dir.join("shapes.cpp");
    std::fs::write(
        &cpp,
        "struct Shape { int sides; virtual int area() const { return sides; } };\n\
         extern \"C\" int measure(const Shape *s) { return s->area() + s->sides; }\n\
         extern \"C\" void _start() { Shape s; s.sides = 3; for (;;) measure(&s); }\n",
    )
    .unwrap();

    let rust = dir.join("shapes.rs");
    std::fs::write(
        &rust,
        "#![no_std]\n#![no_main]\n\
         pub struct Shape { pub sides: u32, pub name: Option<&'static str> }\n\
         #[unsafe(no_mangle)] pub extern \"C\" fn measure(s: &Shape) -> u32 { s.sides + s.name.map_or(0, |n| n.len() as u32) }\n\
         #[panic_handler] fn panic(_: &core::panic::PanicInfo) -> ! { loop {} }\n",
    )
    .unwrap();

    let mut inputs = Vec::new();
    let binary = dir.join("shapes-cpp");

    if run(Command::new("g++")
        .args([
            "-g",
            "-O1",
            "-nostdlib",
            "-no-pie",
            "-fno-exceptions",
            "-fno-rtti",
            "-w",
        ])
        .arg(&cpp)
        .arg("-o")
        .arg(&binary))
    {
        inputs.push(("C++", binary));
    }

    let object = dir.join("shapes-rs.o");

    if run(Command::new("rustc")
        .args([
            "-g",
            "-O",
            "--edition=2024",
            "--crate-type=lib",
            "--emit=obj",
            "-o",
        ])
        .arg(&object)
        .arg(&rust))
    {
        inputs.push(("Rust", object));
    }

    assert!(!inputs.is_empty(), "neither g++ nor rustc built a fixture");
    println!(
        "engine languages: {:?}",
        inputs.iter().map(|(l, _)| l).collect::<Vec<_>>()
    );

    let cancel = Cancellation::default();

    for (language, binary) in &inputs {
        let mut analysis = Engine::discover()
            .analyze_with(binary, None, &Default::default(), &cancel)
            .unwrap();
        let debug = kirin_app::types::debug::layer(&analysis.program, binary).unwrap();
        assert_eq!(
            debug.engine_language.as_deref(),
            Some(*language),
            "{binary:?}"
        );
        assert!(!debug.from_kirin());
        // The layer contains only types. It has no signatures, globals, or locals.
        assert!(debug.functions.is_empty() && debug.globals.is_empty() && debug.locals.is_empty());
        let (id, shape) = debug
            .types
            .by_name("Shape")
            .and_then(|id| Some((id, debug.types.get(id)?.clone())))
            .unwrap_or_else(|| panic!("{language}: no Shape among {:?}", debug.types.len()));
        analysis.program.debug = std::sync::Arc::new(debug);
        let program = analysis.program;
        let knowledge = kirin_app::knowledge::Knowledge::load_at(
            &program,
            Some(binary),
            dir.join(format!("{language}.kirin")),
        )
        .unwrap();
        let mut renamed = shape;
        renamed.name = "Polygon".into();
        let error = knowledge
            .edit_types(
                knowledge.revision(),
                &program,
                Action::AddType,
                &[kirin_app::knowledge::types::TypeEdit::Set(id, renamed)],
            )
            .err()
            .unwrap_or_else(|| panic!("{language}: a debug type was edited"));
        assert!(error.contains(&format!("{language} debug info")), "{error}");
        // The names in the decompiled output come from the engine's reading of the debug info.
        let measure = program
            .functions
            .iter()
            .find(|f| f.name == "measure")
            .unwrap_or_else(|| panic!("{language}: no measure"));
        let output = DecompileRequest::default()
            .run_with_knowledge(binary, &program, measure.start, Some(&knowledge))
            .unwrap()
            .display;
        assert!(output.code.contains("measure("), "{}", output.code);
        assert!(output.code.contains("sides"), "{language}: {}", output.code);
    }

    let _ = std::fs::remove_dir_all(&dir);
}

//
// MARK: PDBs
//

/// The PDB of a PE is stored in its project. The project finds the PDB again after the program
/// moves without it.
#[test]
#[ignore = "requires kirin-engine, clang-cl and rust-lld"]
fn a_pdb_travels_with_its_project() {
    use kirin_app::{project, types::debug::layer};
    let dir = std::env::temp_dir().join(format!("kirin-pdb-project-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let Some((_, binary)) = builds(&dir)
        .into_iter()
        .find(|(name, _)| name == "clang-cl-x86_64-O1")
    else {
        panic!("clang-cl and rust-lld could not build a PE with a PDB");
    };
    let cancel = Cancellation::default();
    let mut analysis = Engine::discover()
        .analyze_with(&binary, None, &Default::default(), &cancel)
        .unwrap();
    let debug = layer(&analysis.program, &binary).unwrap();
    assert!(debug.from_kirin(), "no PDB was read");
    assert_eq!(debug.files.len(), 1, "the PDB is the debug info's file");
    let sum = analysis
        .program
        .functions
        .iter()
        .find(|f| f.name == "sum")
        .unwrap()
        .start;
    assert!(debug.functions.contains_key(&sum));
    analysis.program.debug = std::sync::Arc::new(debug);
    let dirs = project::Directories {
        working: dir.join("working"),
        unpacked: dir.join("unpacked"),
    };
    let knowledge = project::create_in(&dirs, &analysis.program, Some(&binary)).unwrap();

    assert!(
        knowledge.sources().iter().any(|s| s.name.ends_with(".pdb")),
        "{:?}",
        knowledge.sources()
    );

    let file = dir.join("p.kirin");
    project::save(&knowledge, &file).unwrap();

    // The program is moved without its PDB, and then the PDB is deleted from the original folder.
    let moved = dir.join("elsewhere");
    std::fs::create_dir_all(&moved).unwrap();
    let copy = moved.join("program.exe");
    std::fs::copy(&binary, &copy).unwrap();
    std::fs::remove_file(binary.with_extension("pdb")).unwrap();
    assert!(
        !layer(&analysis.program, &copy).unwrap().from_kirin(),
        "the PDB was found without the project"
    );

    let opened = project::open_in(&dirs, &file).unwrap();
    assert_eq!(opened.programs.len(), 1);
    let found = layer(&analysis.program, &copy).unwrap();
    assert!(
        found.functions.contains_key(&sum),
        "the embedded PDB was not found"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// A PE whose PDB is not at the path in the program is reported as missing with the name of the
/// PDB.
///
/// A PDB that the user chooses is read only if the program was linked with it. After the PDB is
/// chosen, the analysis reads it.
#[test]
#[ignore = "requires kirin-engine, clang-cl and rust-lld"]
fn a_chosen_pdb_must_match_its_program() {
    use kirin_app::types::debug::{Available, DebugFile, available, choose_pdb, layer};
    let dir = std::env::temp_dir().join(format!("kirin-pdb-choose-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let built = builds(&dir);
    let exe = |wanted: &str| {
        built
            .iter()
            .find(|(name, _)| name == wanted)
            .map(|(_, binary)| binary.clone())
            .expect("clang-cl and rust-lld could not build a PE with a PDB")
    };
    let (binary, other) = (exe("clang-cl-x86_64-O1"), exe("clang-cl-i686-O1"));
    let cancel = Cancellation::default();
    let program = Engine::discover()
        .analyze_with(&binary, None, &Default::default(), &cancel)
        .unwrap()
        .program;
    let pdb = binary.with_extension("pdb");

    assert_eq!(
        available(&program, &binary),
        Available {
            dwarf: false,
            dwarf_file: None,
            pdb: Some(DebugFile::Found(pdb.clone()))
        }
    );

    // The PDB is moved to another name and folder, where the search does not find it.
    let hidden = dir.join("hidden");
    std::fs::create_dir_all(&hidden).unwrap();
    let chosen = hidden.join("symbols.pdb");
    std::fs::rename(&pdb, &chosen).unwrap();
    assert_eq!(
        available(&program, &binary),
        Available {
            dwarf: false,
            dwarf_file: None,
            pdb: Some(DebugFile::Missing {
                name: "clang-cl-x86_64-O1.pdb".into()
            })
        }
    );
    assert!(!layer(&program, &binary).unwrap().from_kirin());
    let refused = choose_pdb(&binary, &other.with_extension("pdb")).unwrap_err();
    assert!(refused.contains("different build"), "{refused}");
    let refused = choose_pdb(&binary, &other).unwrap_err();
    assert!(refused.contains("not a PDB"), "{refused}");
    choose_pdb(&binary, &chosen).unwrap();
    assert_eq!(
        available(&program, &binary).pdb,
        Some(DebugFile::Found(chosen))
    );

    let read = layer(&program, &binary).unwrap();
    assert!(read.from_kirin(), "the chosen PDB was not read");

    // Functions that the engine named `sub_*` get their names from the debug info.
    let mut named = program.clone();
    for function in named.functions.iter_mut() {
        function.name = format!("sub_{:x}", function.start);
    }

    named.debug = std::sync::Arc::new(read);
    kirin_app::types::debug::name_functions(&mut named);
    assert!(named.functions.iter().any(|f| f.name == "sum"));

    // An ELF with DWARF has only DWARF debug info, and a stripped copy has none.
    let elf = exe("gcc-x86_64-O0");
    let program = Engine::discover()
        .analyze_with(&elf, None, &Default::default(), &cancel)
        .unwrap()
        .program;

    assert_eq!(
        available(&program, &elf),
        Available {
            dwarf: true,
            dwarf_file: None,
            pdb: None
        }
    );

    let stripped = dir.join("stripped");
    assert!(run(Command::new("strip")
        .arg("-o")
        .arg(&stripped)
        .arg(&elf)));
    assert_eq!(available(&program, &stripped), Available::default());
    let _ = std::fs::remove_dir_all(&dir);
}
