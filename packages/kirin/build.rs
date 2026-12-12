//! Embedding of the bundled themes, icons, and translation catalogs into the binary.
//!
//! The themes are `themes/*.css`, the icons are `icons/*.svg`, and the catalogs are
//! `locales/<locale>/*.ftl`. Adding a file to any of these folders bundles it without further
//! changes. On Windows, the build script also gives the executable
//! Kirin's icon and version information.

use std::{env, fs, path::Path};

fn main() {
    themes();
    icons();
    locales();
    #[cfg(windows)]
    windows_resources();
}

/// Embeds the application icon and version information into the Windows executable.
///
/// Explorer and the taskbar show them. The version comes from the package.
///
/// The `cfg(windows)` gate checks the host that runs the build script, not the target. A
/// cross-compile to Windows from another host therefore skips these resources.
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

/// Returns the files with `extension` in the crate directory `name` sorted by path.
///
/// The directory and each returned file are registered with `rerun-if-changed`, so adding,
/// removing, or editing one of them reruns the build script.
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

/// Generates one constant per icon, named after its file.
///
/// For example, `square-function.svg` becomes `SQUARE_FUNCTION`.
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

/// Generates the list of translation catalog files, one `Resource` per file.
fn locales() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("locales");
    println!("cargo::rerun-if-changed={}", root.display());
    let mut locales: Vec<_> = fs::read_dir(&root)
        .expect("locales folder")
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| path.is_dir())
        .collect();
    locales.sort();
    let mut out = String::from("&[\n");
    for locale in locales {
        let folder = locale.strip_prefix(env!("CARGO_MANIFEST_DIR")).unwrap();
        let tag = locale.file_name().unwrap().to_string_lossy();
        for path in files(&folder.to_string_lossy(), "ftl") {
            let name = path.file_name().unwrap().to_string_lossy();
            out.push_str(&format!(
                "    Resource {{ locale: {tag:?}, name: {name:?}, source: include_str!({:?}) }},\n",
                path.display().to_string()
            ));
        }
    }
    out.push_str("]\n");
    let target = Path::new(&env::var("OUT_DIR").unwrap()).join("locales.rs");
    fs::write(target, out).expect("write locale list");
}
