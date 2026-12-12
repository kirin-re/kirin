//! Split debug info tests.
//!
//! These tests read debug info that is stored outside the program's own sections.
//!
//! The cases are compressed sections, separate debug files, and dwz supplementary files. A
//! separate debug file is found through its `.gnu_debuglink` or build ID, or the user chooses it.
//! The tests need gcc, objcopy, dwz, and the pinned Kuna engine, which is found through
//! `KIRIN_ENGINE` or the search path.

use kirin_analysis::{
    Cancellation, Engine,
    debug_info::separate::{self, Located},
};
use kirin_app::types::debug::{
    Available, DebugFile, available, choose_debug_file, declarations, layer,
};
use std::{
    path::{Path, PathBuf},
    process::Command,
};

const HEADER: &str = "struct point { int x; int y; };\n\
    struct shape { int sides; long area; struct point corner; const char *name; };\n\
    typedef struct shape shape_t;\n";

fn run(command: &mut Command) {
    let status = command.status().expect("the tool runs");
    assert!(status.success(), "{command:?} failed");
}

/// Builds `name` in `dir` from a C program that uses the shared header.
///
/// Returns the path of the binary. The program defines `function`, and `main` calls it.
/// The header is also written to `dir`, and `flags` are passed to gcc.
fn build(dir: &Path, name: &str, function: &str, flags: &[&str]) -> PathBuf {
    std::fs::write(dir.join("shape.h"), HEADER).unwrap();
    let source = dir.join(format!("{name}.c"));
    std::fs::write(
        &source,
        format!(
            "#include \"shape.h\"\n\
             int {function}(shape_t *s) {{ return s->area + s->corner.x; }}\n\
             int main(int c, char **v) {{ shape_t s = {{c, 2, {{3, 4}}, v[0]}}; return {function}(&s); }}\n"
        ),
    )
    .unwrap();
    let binary = dir.join(name);
    run(Command::new("gcc")
        .args(["-g", "-O1", "-Wl,--build-id"])
        .args(flags)
        .arg("-o")
        .arg(&binary)
        .arg(&source));
    binary
}

fn directory(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("kirin-split-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn program(path: &Path) -> kirin_core::program::Program {
    Engine::discover()
        .load(path, None, &Cancellation::default())
        .unwrap()
        .program
}

fn types_text(path: &Path) -> String {
    declarations(path, None).unwrap().0.text
}

#[test]
#[ignore = "requires gcc and the kirin-engine"]
fn compressed_debug_sections_are_read() {
    let dir = directory("compressed");
    for compression in ["zlib", "zstd"] {
        let binary = build(
            &dir,
            &format!("p_{compression}"),
            "area_of",
            &[&format!("-gz={compression}")],
        );
        let available = available(&program(&binary), &binary);
        assert!(available.dwarf, "{compression}: {available:?}");
        let text = types_text(&binary);
        assert!(text.contains("struct shape"), "{compression}: {text}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
#[ignore = "requires gcc, objcopy and the kirin-engine"]
fn a_separate_debug_file_is_found_checked_and_chosen() {
    let dir = directory("separate");
    let full = build(&dir, "a", "area_of", &[]);
    let other = build(&dir, "b", "sides_of", &[]);
    let debug = dir.join("a.debug");
    let stripped = dir.join("a.stripped");

    run(Command::new("objcopy")
        .arg("--only-keep-debug")
        .arg(&full)
        .arg(&debug));

    run(Command::new("objcopy")
        .arg("--strip-debug")
        .arg(format!("--add-gnu-debuglink={}", debug.display()))
        .arg(&full)
        .arg(&stripped));

    let loaded = program(&stripped);

    // The debug file is found beside the binary through its debug link.
    assert_eq!(
        available(&loaded, &stripped),
        Available {
            dwarf: false,
            dwarf_file: Some(DebugFile::Found(debug.clone())),
            pdb: None
        }
    );

    let info = layer(&loaded, &stripped).unwrap();
    assert!(
        !info.functions.is_empty(),
        "no functions from the debug file"
    );
    assert_eq!(
        info.files.len(),
        1,
        "the debug file is the debug info's file"
    );
    assert!(info.names.values().any(|name| name == "area_of"));

    // The same file is found under a debug root, by build ID.
    let root = dir.join("root");
    let bytes = std::fs::read(&stripped).unwrap();
    let id = {
        use object::Object;
        object::File::parse(&*bytes)
            .unwrap()
            .build_id()
            .unwrap()
            .unwrap()
            .to_vec()
    };
    let hex: String = id.iter().map(|b| format!("{b:02x}")).collect();
    let by_id = root
        .join(".build-id")
        .join(&hex[..2])
        .join(format!("{}.debug", &hex[2..]));
    std::fs::create_dir_all(by_id.parent().unwrap()).unwrap();
    let hidden = dir.join("elsewhere.debug");
    std::fs::rename(&debug, &hidden).unwrap();
    std::fs::copy(&hidden, &by_id).unwrap();

    match separate::locate_in(&bytes, &stripped, &[root]) {
        Some(Located::Found(found)) => assert_eq!(found.path, by_id),
        _ => panic!("not found by build ID"),
    }

    // Without the file, the debug info is missing. Choosing a file from another build, or the
    // program itself, is refused.
    assert_eq!(
        available(&loaded, &stripped).dwarf_file,
        Some(DebugFile::Missing {
            name: "a.debug".into()
        })
    );

    let refused = choose_debug_file(&stripped, &other).unwrap_err();
    assert!(refused.contains("different build"), "{refused}");
    let refused = choose_debug_file(&stripped, &stripped).unwrap_err();
    assert!(refused.contains("no debug information"), "{refused}");
    choose_debug_file(&stripped, &hidden).unwrap();
    assert_eq!(
        available(&loaded, &stripped).dwarf_file,
        Some(DebugFile::Found(hidden))
    );
    assert!(types_text(&stripped).contains("struct shape"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
#[ignore = "requires gcc, objcopy, dwz and the kirin-engine"]
fn dwz_supplementary_files_are_followed() {
    let dir = directory("dwz");
    let a = build(&dir, "a", "area_of", &[]);
    let b = build(&dir, "b", "sides_of", &[]);

    run(Command::new("dwz").current_dir(&dir).args([
        "-m",
        "common.dwz",
        "-M",
        "common.dwz",
        "a",
        "b",
    ]));

    // dwz moved the shared types into the supplementary file.
    let text = types_text(&a);
    assert!(text.contains("struct shape"), "{text}");
    assert!(text.contains("struct point"), "{text}");
    assert!(types_text(&b).contains("struct shape"));
    let info = layer(&program(&a), &a).unwrap();
    assert_eq!(info.files.len(), 1, "the supplementary file is embedded");

    // The debug info is split off as well. The debug file still needs the supplementary file.
    let debug = dir.join("a.debug");
    let stripped = dir.join("a.stripped");

    run(Command::new("objcopy")
        .arg("--only-keep-debug")
        .arg(&a)
        .arg(&debug));

    run(Command::new("objcopy")
        .arg("--strip-debug")
        .arg(format!("--add-gnu-debuglink={}", debug.display()))
        .arg(&a)
        .arg(&stripped));

    let info = layer(&program(&stripped), &stripped).unwrap();
    assert_eq!(info.files.len(), 2, "debug file and supplementary file");
    assert!(types_text(&stripped).contains("struct point"));

    // Without the supplementary file, the missing file is reported as `common.dwz`.
    std::fs::rename(dir.join("common.dwz"), dir.join("moved.dwz")).unwrap();
    assert_eq!(
        available(&program(&stripped), &stripped).dwarf_file,
        Some(DebugFile::Missing {
            name: "common.dwz".into()
        })
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// Checks that a separate debug file embedded in the project is still found after the program
/// moves.
///
/// The program is copied elsewhere, and its original debug file is deleted. The debug info is found
/// again once the project is opened.
#[test]
#[ignore = "requires gcc, objcopy and the kirin-engine"]
fn a_separate_debug_file_travels_with_its_project() {
    use kirin_app::project;
    let dir = directory("project");
    let full = build(&dir, "a", "area_of", &[]);
    let debug = dir.join("a.debug");
    let stripped = dir.join("a.stripped");

    run(Command::new("objcopy")
        .arg("--only-keep-debug")
        .arg(&full)
        .arg(&debug));

    run(Command::new("objcopy")
        .arg("--strip-debug")
        .arg(format!("--add-gnu-debuglink={}", debug.display()))
        .arg(&full)
        .arg(&stripped));

    let mut loaded = program(&stripped);
    let info = layer(&loaded, &stripped).unwrap();
    assert!(info.from_kirin());
    loaded.debug = std::sync::Arc::new(info);
    let dirs = project::Directories {
        working: dir.join("working"),
        unpacked: dir.join("unpacked"),
    };
    let knowledge = project::create_in(&dirs, &loaded, Some(&stripped)).unwrap();

    assert!(
        knowledge.sources().iter().any(|s| s.name == "a.debug"),
        "{:?}",
        knowledge.sources()
    );

    let file = dir.join("p.kirin");
    project::save(&knowledge, &file).unwrap();
    let moved = dir.join("elsewhere");
    std::fs::create_dir_all(&moved).unwrap();
    let copy = moved.join("a.stripped");
    std::fs::copy(&stripped, &copy).unwrap();
    std::fs::remove_file(&debug).unwrap();
    assert!(
        !layer(&loaded, &copy).unwrap().from_kirin(),
        "found without the project"
    );

    project::open_in(&dirs, &file).unwrap();
    assert!(
        layer(&loaded, &copy).unwrap().from_kirin(),
        "the embedded debug file was not found"
    );

    let _ = std::fs::remove_dir_all(&dir);
}
