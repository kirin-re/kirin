//! Analysis after import: a program loads without discovery, is analyzed
//! with chosen options (DWARF types on or off, FLIRT signatures naming a
//! stripped library function), and its project remembers how, so a
//! reopened project restores the analysis or asks for it again. A raw
//! image names the library functions background decoding finds.
#![cfg(all(target_os = "linux", target_arch = "x86_64"))]
use kirin_application::{
    open::{self, OpenRequest},
    project,
};
use kirin_domain::analysis::AnalysisOptions;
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
#[ignore = "requires the pinned Kuna executable and an x86-64 C and C++ toolchain"]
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
    let engine = std::env::var_os("KIRIN_KUNA").map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime/kuna/kuna"),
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

    // Loading reads no functions: the symbols are labels until analysis.
    let typed = root.join("typed");
    let request = OpenRequest::default();
    let loaded = request.open(&typed, None).unwrap();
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

    // A stripped program names its library function from the signature.
    let stripped = root.join("stripped");
    let loaded = request.open(&stripped, None).unwrap();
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
    assert!(identified.program.library_functions.contains(&helper));
    assert!(
        identified
            .notes
            .iter()
            .any(|note| note.contains("missing.fid")),
        "{:?}",
        identified.notes
    );

    // The project records the analysis; reopened, the cache restores it,
    // and without the cache the program loads with the options still to run.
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
    assert!(cached.program.library_functions.contains(&helper));
    std::fs::remove_dir_all(root.join("cache")).unwrap();
    let (fresh, pending) = OpenRequest::default().load_program(program).unwrap();
    assert!(fresh.program.analysis.is_none());
    assert_eq!(pending.as_ref(), Some(&signed));
    project::discard(&reopened.knowledge);
    assert!(open::restore(&identified.program.image).is_err());

    // C++ names come back demangled, name-only, as the engine prints the
    // program's own symbols.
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
    let loaded = request.open(&geo, None).unwrap();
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

    // A raw image (the stripped program's code at its own address, entered
    // at main) has only its entry at import; background decoding reaches
    // helper_sum by its call, and once its queue drains, matching names it.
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
    let raw = kirin_domain::raw_image::RawImage {
        target: "x86:LE:64:default:gcc".into(),
        isa: None,
        base: text,
        entry: Some(main),
        block_name: "text".into(),
        writable: false,
        source_identity: open::source_identity(&input).unwrap(),
        regions: vec![],
    };
    let signed = AnalysisOptions {
        signatures: vec![root.join("library.sig")],
        ..AnalysisOptions::default()
    };
    let imported = request.run_raw(&input, &raw, &signed).unwrap();
    assert_eq!(imported.program.analysis.as_ref(), Some(&signed));
    assert!(imported.program.library_functions.is_empty());
    let analysis = kirin_application::decode::background::BackgroundAnalysis::default();
    let mut program = std::sync::Arc::new(imported.program);
    let started = std::time::Instant::now();
    while !analysis.idle() {
        program = analysis
            .run_batch(&input, &program, &[], &Default::default())
            .unwrap()
            .view
            .program;
        assert!(started.elapsed() < std::time::Duration::from_secs(120));
    }
    let function = program
        .functions
        .iter()
        .find(|f| f.start == helper)
        .expect("background decoding reaches helper_sum");
    assert_eq!(function.name, "helper_sum");
    assert!(program.library_functions.contains(&helper));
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
