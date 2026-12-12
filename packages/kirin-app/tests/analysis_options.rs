//! Tests of analysis after import.
//!
//! A program loads without discovery and is then analyzed with chosen options, such as DWARF types
//! on or off and FLIRT signatures for stripped library functions. The project saves those options.
//! A reopened project restores the analysis or requests it again. Background decoding finds the
//! library functions of a raw image.

#![cfg(all(target_os = "linux", target_arch = "x86_64"))]
use kirin_app::{
    analysis::{
        open::{self, OpenRequest, Target},
        signatures,
    },
    project,
};
use kirin_core::analysis::{AnalysisOptions, SignatureKind};
use std::{path::Path, process::Command};

const LIBRARY: &str = r#"
int helper_sum(const int *values, int count) {
    int sum = 0;
    for (int i = 0; i < count; i++) {
        int v = values[i];
        sum += (v * 3) ^ (i + 0x55);
        if (sum > 100000) sum -= v << 2;
    }
    return sum;
}
"#;
const CPP_LIBRARY: &str = r#"
namespace geo {
struct Shape { int sides; virtual int area(int k) const; };
int Shape::area(int k) const {
    int s = 0;
    for (int i = 0; i < sides * k; i++) s += (i ^ 0x55) * 3;
    return s;
}
int count(const char *s, char c) { int n = 0; for (; *s; s++) if (*s == c) n += 3; return n; }
}
"#;
const CPP_MAIN: &str = r#"
namespace geo {
struct Shape { int sides; virtual int area(int k) const; };
int count(const char *s, char c);
}
int main(int argc, char **argv) {
    geo::Shape shape;
    shape.sides = argc;
    return shape.area(2) + geo::count(argv[0], 'a');
}
"#;
const MAIN: &str = r#"
struct pair { int left; long right; };
struct pair global_pair;
int helper_sum(const int *values, int count);
int main(int argc, char **argv) {
    int values[4] = { argc, 2, 3, 4 };
    global_pair.left = helper_sum(values, 4);
    return global_pair.left + (argv != 0);
}
"#;

fn run(root: &Path, program: &str, args: &[&str]) {
    let status = Command::new(program)
        .current_dir(root)
        .args(args)
        .status()
        .unwrap();
    assert!(status.success(), "{program} {args:?}");
}

#[test]
#[ignore = "requires kirin-engine and an x86-64 C and C++ toolchain"]
fn programs_load_then_analyze_with_their_options() {
    let Some(root) = std::env::var_os("KIRIN_ANALYSIS_TEST_ROOT") else {
        let root =
            std::env::temp_dir().join(format!("kirin-analysis-options-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let result = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "programs_load_then_analyze_with_their_options",
                "--ignored",
                "--nocapture",
            ])
            .env("KIRIN_ANALYSIS_TEST_ROOT", &root)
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
    std::fs::write(root.join("library.c"), LIBRARY).unwrap();
    std::fs::write(root.join("main.c"), MAIN).unwrap();
    run(&root, "cc", &["-c", "-O1", "-fno-pic", "library.c"]);
    run(
        &root,
        "cc",
        &["-g", "-O1", "-no-pie", "main.c", "library.o", "-o", "typed"],
    );

    run(&root, "strip", &["-o", "stripped", "typed"]);
    let engine = std::env::var_os("KIRIN_ENGINE").map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/debug/kirin-engine"),
        std::path::PathBuf::from,
    );
    let engine = engine.to_string_lossy().into_owned();

    run(
        &root,
        &engine,
        &[
            "flirt",
            "make",
            "library.o",
            "-o",
            "library.pat",
            "--sig",
            "library.sig",
        ],
    );

    let helper = String::from_utf8(
        Command::new("nm")
            .arg(root.join("typed"))
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap()
    .lines()
    .find_map(|line| {
        let (address, name) = line.split_once(' ')?;
        name.ends_with(" helper_sum")
            .then(|| u64::from_str_radix(address, 16).unwrap())
    })
    .unwrap();

    // Loading finds no functions, so the symbols are labels until analysis.
    let typed = root.join("typed");
    let request = OpenRequest::default();
    let loaded = request.load(Target::File(&typed)).unwrap();
    assert!(loaded.program.analysis.is_none());
    assert!(loaded.program.functions.is_empty());
    assert!(loaded.program.labels.values().any(|name| name == "main"));

    let defaults = AnalysisOptions::default();
    let analyzed = request.analyze(&loaded.program, &typed, &defaults).unwrap();
    assert_eq!(analyzed.program.analysis.as_ref(), Some(&defaults));
    assert!(analyzed.program.revision > loaded.program.revision);
    assert!(analyzed.program.functions.iter().any(|f| f.name == "main"));
    assert!(!analyzed.program.debug.types.is_empty(), "DWARF types read");

    let no_dwarf = AnalysisOptions {
        dwarf: false,
        ..AnalysisOptions::default()
    };
    let plain = request.analyze(&loaded.program, &typed, &no_dwarf).unwrap();
    assert_eq!(plain.program.analysis.as_ref(), Some(&no_dwarf));
    assert!(plain.program.debug.types.is_empty(), "DWARF off reads none");

    // In a stripped program, the library function is named from the signature.
    let stripped = root.join("stripped");
    let loaded = request.load(Target::File(&stripped)).unwrap();
    let signed = AnalysisOptions {
        signatures: vec![root.join("library.sig"), root.join("missing.fid")],
        ..AnalysisOptions::default()
    };
    let identified = request
        .analyze(&loaded.program, &stripped, &signed)
        .unwrap();
    let function = identified
        .program
        .functions
        .iter()
        .find(|f| f.start == helper)
        .expect("a function at helper_sum");
    assert_eq!(function.name, "helper_sum");
    let matched = &identified.program.library_functions[&helper];
    assert_eq!(matched.by, kirin_core::analysis::SignatureKind::Flirt);
    assert_eq!(
        matched.file.as_deref(),
        Some(root.join("library.sig").as_path())
    );
    assert_eq!(
        kirin_app::analysis::messages::library_match_text(matched),
        "matched by library.sig"
    );
    assert!(
        identified.notes.iter().any(|note| matches!(
            note,
            kirin_core::note::Note::SignatureFileMissing { path } if path.ends_with("missing.fid")
        )),
        "{:?}",
        identified.notes
    );

    // A function that the user creates where analysis found none is matched once background
    // decoding empties its queue. Composition then names the function from that match.
    let mut unfound = identified.program.clone();
    unfound.functions.retain(|f| f.start != helper);
    unfound.library_functions.clear();
    unfound.identified.remove(&helper);
    let created: std::collections::BTreeSet<u64> = [helper].into();
    assert!(!open::identification_owed(&unfound, &Default::default()));
    assert!(open::identification_owed(&unfound, &created));
    let analysis = kirin_app::analysis::decode::background::BackgroundAnalysis::default();
    analysis.reconcile_unmatched(true);
    let mut program = std::sync::Arc::new(unfound);
    let started = std::time::Instant::now();

    while !analysis.idle() {
        if let Some(view) = analysis
            .run_batch(&stripped, &program, &[], &Default::default(), &created)
            .unwrap()
            .view
        {
            program = view.program;
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(60));
    }

    assert_eq!(program.library_functions[&helper].name, "helper_sum");
    assert!(!open::identification_owed(&program, &created));
    let mut composed = (*program).clone();
    kirin_app::knowledge::apply_function_edits(
        &mut composed,
        &[(helper, Default::default())].into(),
    );

    assert_eq!(
        composed.functions.starting_at(helper).unwrap().name,
        "helper_sum"
    );

    // The project saves the analysis. When the project is reopened with its cache, the analysis is
    // restored. Without the cache, the program is loaded, and its options are still to run.
    let knowledge = project::create(&loaded.program, Some(&stripped)).unwrap();
    let knowledge = project::record_analysis(&knowledge, &identified.program).unwrap();
    let file = root.join("stripped.kirin");
    project::save(&knowledge, &file).unwrap();
    project::discard(&knowledge);
    let reopened = project::open(&file).unwrap();
    let program = &reopened.programs[0];
    assert_eq!(program.analysis.as_ref(), Some(&signed));
    let (cached, pending) = OpenRequest::default().load_program(program).unwrap();
    assert!(pending.is_none());
    assert!(cached.program.library_functions.contains_key(&helper));
    std::fs::remove_dir_all(root.join("cache")).unwrap();
    let (fresh, pending) = OpenRequest::default().load_program(program).unwrap();
    assert!(fresh.program.analysis.is_none());
    assert_eq!(pending.as_ref(), Some(&signed));
    project::discard(&reopened.knowledge);

    // The signature file contains the original C++ symbols, which the server demangles into names
    // such as `geo::count`.
    std::fs::write(root.join("geo.cpp"), CPP_LIBRARY).unwrap();
    std::fs::write(root.join("geo_main.cpp"), CPP_MAIN).unwrap();
    run(&root, "c++", &["-c", "-O1", "-fno-pic", "geo.cpp"]);
    run(
        &root,
        "c++",
        &["-O1", "-no-pie", "geo_main.cpp", "geo.o", "-o", "geo_typed"],
    );

    run(&root, "strip", &["-o", "geo_stripped", "geo_typed"]);
    run(
        &root,
        &engine,
        &[
            "flirt", "make", "geo.o", "-o", "geo.pat", "--sig", "geo.sig",
        ],
    );

    let geo = root.join("geo_stripped");
    let loaded = request.load(Target::File(&geo)).unwrap();
    let options = AnalysisOptions {
        signatures: vec![root.join("geo.sig")],
        ..AnalysisOptions::default()
    };
    let named = request.analyze(&loaded.program, &geo, &options).unwrap();

    for (mangled, name) in [
        ("_ZNK3geo5Shape4areaEi", "geo::Shape::area"),
        ("_ZN3geo5countEPKcc", "geo::count"),
    ] {
        let address = symbol_in(&root.join("geo_typed"), mangled);
        let function = named.program.functions.starting_at(address).unwrap();
        assert_eq!(function.name, name);
    }

    // The raw image contains the code of the stripped program at its own address, with main as its
    // entry. At import, the only function is the entry. Background decoding reaches helper_sum
    // through its call, and matching names it once the queue empties.
    let main = symbol(&root, "main");
    run(
        &root,
        "objcopy",
        &[
            "-O",
            "binary",
            "--only-section=.text",
            "stripped",
            "text.bin",
        ],
    );

    let text = section_address(&root, ".text");
    let input = root.join("text.bin");
    let raw = kirin_core::raw_image::RawImage::whole_file(
        "x86:LE:64:default:gcc",
        &open::source_identity(&input).unwrap(),
        text,
        std::fs::metadata(&input).unwrap().len(),
    );
    let signed = AnalysisOptions {
        signatures: vec![root.join("library.sig")],
        entry: Some(main),
        ..AnalysisOptions::default()
    };
    let imported = request
        .open(
            Target::Raw {
                file: &input,
                raw: &raw,
            },
            &signed,
        )
        .unwrap();
    assert_eq!(imported.program.analysis.as_ref(), Some(&signed));
    assert!(imported.program.library_functions.is_empty());
    let analysis = kirin_app::analysis::decode::background::BackgroundAnalysis::default();
    let mut program = std::sync::Arc::new(imported.program);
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
        assert!(started.elapsed() < std::time::Duration::from_secs(120));
    }

    let function = program
        .functions
        .iter()
        .find(|f| f.start == helper)
        .expect("background decoding reaches helper_sum");
    assert_eq!(function.name, "helper_sum");
    assert!(program.library_functions.contains_key(&helper));
    assert!(
        program
            .functions
            .iter()
            .all(|f| program.identified.contains(&f.start))
    );
}

fn symbol(root: &Path, name: &str) -> u64 {
    symbol_in(&root.join("typed"), name)
}

fn symbol_in(file: &Path, name: &str) -> u64 {
    let listing = Command::new("nm").arg(file).output().unwrap();
    String::from_utf8(listing.stdout)
        .unwrap()
        .lines()
        .find_map(|line| {
            let (address, rest) = line.split_once(' ')?;
            (rest.split(' ').nth(1)? == name).then(|| u64::from_str_radix(address, 16).unwrap())
        })
        .unwrap()
}

fn section_address(root: &Path, name: &str) -> u64 {
    let headers = Command::new("readelf")
        .args(["-SW"])
        .arg(root.join("stripped"))
        .output()
        .unwrap();
    String::from_utf8(headers.stdout)
        .unwrap()
        .lines()
        .find_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let at = fields.iter().position(|f| *f == name)?;
            u64::from_str_radix(fields.get(at + 2)?, 16).ok()
        })
        .unwrap()
}

const OTHER_MAIN: &str = r#"
#include <stdlib.h>
int helper_sum(const int *values, int count);
static int noise(int q) { int r = 0; for (int i = 0; i < q; i++) r += rand() % (i + 1); return r; }
int main(int argc, char **argv) {
    int values[3] = { argc, noise(argc), 3 };
    return helper_sum(values, 3) * 7 + (argv != 0);
}
"#;

/// Checks that a function in another program is named from signatures that the first program
/// exports. The other program is stripped and placed at a different address.
#[test]
#[ignore = "requires kirin-engine and an x86-64 C toolchain"]
fn exported_signatures_name_another_programs_functions() {
    let Some(root) = std::env::var_os("KIRIN_EXPORT_TEST_ROOT") else {
        let root = std::env::temp_dir().join(format!("kirin-export-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let result = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "exported_signatures_name_another_programs_functions",
                "--ignored",
                "--nocapture",
            ])
            .env("KIRIN_EXPORT_TEST_ROOT", &root)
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
    std::fs::write(root.join("library.c"), LIBRARY).unwrap();
    std::fs::write(root.join("main.c"), MAIN).unwrap();
    std::fs::write(root.join("other.c"), OTHER_MAIN).unwrap();
    run(&root, "cc", &["-c", "-O1", "-fno-pic", "library.c"]);
    run(
        &root,
        "cc",
        &["-O1", "-no-pie", "main.c", "library.o", "-o", "first"],
    );

    run(
        &root,
        "cc",
        &["-O1", "-no-pie", "other.c", "library.o", "-o", "other"],
    );

    run(&root, "strip", &["-o", "other.stripped", "other"]);
    let (first_at, other_at) = (
        symbol_in(&root.join("first"), "helper_sum"),
        symbol_in(&root.join("other"), "helper_sum"),
    );

    assert_ne!(first_at, other_at, "the function moved");

    let request = OpenRequest::default();
    let defaults = AnalysisOptions::default();
    let first = root.join("first");
    let loaded = request.load(Target::File(&first)).unwrap();
    let program = request
        .analyze(&loaded.program, &first, &defaults)
        .unwrap()
        .program;
    let functions = signatures::exportable(&program, None);

    assert!(
        functions.contains(&(first_at, "helper_sum".to_owned())),
        "{functions:?}"
    );

    let other = root.join("other.stripped");
    let loaded = request.load(Target::File(&other)).unwrap();

    for (kind, file) in [
        (SignatureKind::Flirt, "mine.sig"),
        (SignatureKind::Fid, "mine.fid"),
    ] {
        let path = root.join(file);
        let exported = signatures::export(&program, &functions, &first, kind, &path).unwrap();
        assert!(exported.written >= 1, "{kind:?}: {exported:?}");
        let options = AnalysisOptions {
            signatures: vec![path.clone()],
            ..AnalysisOptions::default()
        };
        let named = request
            .analyze(&loaded.program, &other, &options)
            .unwrap()
            .program;
        let function = named
            .functions
            .starting_at(other_at)
            .expect("helper_sum found");
        assert_eq!(function.name, "helper_sum", "{kind:?}");
        let matched = &named.library_functions[&other_at];
        assert_eq!((matched.by, matched.file.as_ref()), (kind, Some(&path)));
        if kind == SignatureKind::Flirt {
            assert_eq!(matched.library.as_deref(), Some("mine"));
        }
    }
}
