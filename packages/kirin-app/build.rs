//! Embedding of the translation catalogs into the library.
//!
//! The catalogs are `locales/<locale>/*.ftl`. Adding a locale folder or a file bundles it without
//! further changes.

use std::{env, fs, path::Path};

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("locales");
    println!("cargo::rerun-if-changed={}", root.display());
    let mut files = Vec::new();
    for locale in fs::read_dir(&root).expect("locales folder") {
        let locale = locale.expect("locale folder").path();
        println!("cargo::rerun-if-changed={}", locale.display());
        for file in fs::read_dir(&locale).expect("locale folder") {
            let file = file.expect("catalog file").path();
            if file.extension().is_some_and(|e| e == "ftl") {
                println!("cargo::rerun-if-changed={}", file.display());
                files.push(file);
            }
        }
    }
    files.sort();
    let mut out = String::from("&[\n");
    for file in files {
        let locale = file
            .parent()
            .unwrap()
            .file_name()
            .unwrap()
            .to_string_lossy();
        let name = file.file_name().unwrap().to_string_lossy();
        out.push_str(&format!(
            "    Resource {{ locale: {locale:?}, name: {name:?}, source: include_str!({:?}) }},\n",
            file.display().to_string()
        ));
    }
    out.push_str("]\n");
    fs::write(
        Path::new(&env::var("OUT_DIR").unwrap()).join("locales.rs"),
        out,
    )
    .expect("write locale list");
}
