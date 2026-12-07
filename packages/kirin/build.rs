//! Embeds every bundled theme (`themes/*.css`) and icon (`icons/*.svg`), so adding one is adding
//! a file. On Windows it also gives the executable Kirin's icon and version information.

use std::{env, fs, path::Path};

fn main() {
    themes();
    icons();
    #[cfg(windows)]
    windows_resources();
}

/// Embeds the application icon and version information into the Windows executable.
///
/// Explorer, the taskbar and the installer show them. The version comes from the package. Kirin
/// is built for Windows only on Windows, so the build script host decides.
#[cfg(windows)]
fn windows_resources() {
    let icon =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packaging/icons/re.kirin.Kirin.ico");
    println!("cargo::rerun-if-changed={}", icon.display());
    winresource::WindowsResource::new()
        .set_icon(&icon.to_string_lossy())
        .set("ProductName", "Kirin")
        .set("FileDescription", "Kirin")
        .compile()
        .expect("the Windows resource compiler embeds the icon and version information");
}

/// Files with `extension` in the crate directory `name`, sorted, each watched.
fn files(name: &str, extension: &str) -> Vec<std::path::PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join(name);
    println!("cargo::rerun-if-changed={}", dir.display());
    let mut files: Vec<_> = fs::read_dir(&dir)
        .expect("asset directory")
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| path.extension().is_some_and(|e| e == extension))
        .collect();
    files.sort();
    for path in &files {
        println!("cargo::rerun-if-changed={}", path.display());
    }
    files
}

fn themes() {
    let mut out = String::from("/// Every bundled theme: its id (the file stem) and its text.\n");
    out.push_str("pub static BUNDLED: &[(&str, &str)] = &[\n");
    for path in files("themes", "css") {
        let id = path.file_stem().unwrap().to_string_lossy();
        out.push_str(&format!(
            "    ({id:?}, include_str!({:?})),\n",
            path.display().to_string()
        ));
    }
    out.push_str("];\n");
    let target = Path::new(&env::var("OUT_DIR").unwrap()).join("bundled_themes.rs");
    fs::write(target, out).expect("write bundled theme list");
}

/// One constant per icon, named after its file: `square-function.svg` is `SQUARE_FUNCTION`.
fn icons() {
    let mut out = String::new();
    for path in files("icons", "svg") {
        let stem = path.file_stem().unwrap().to_string_lossy();
        let name = stem.to_uppercase().replace('-', "_");
        out.push_str(&format!(
            "pub const {name}: &str = include_str!({:?});\n",
            path.display().to_string()
        ));
    }
    let target = Path::new(&env::var("OUT_DIR").unwrap()).join("icons.rs");
    fs::write(target, out).expect("write icon list");
}
