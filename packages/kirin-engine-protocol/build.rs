//! Tag of the Kuna fork that the engine pins.
//!
//! The build script writes it to `$OUT_DIR/engine`.
//!
//! The engine manifest is the only place the tag is written, so Kirin reads it from there.

use std::path::PathBuf;

fn main() {
    let manifest =
        PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let path = manifest.join("../kirin-engine/Cargo.toml");
    println!("cargo:rerun-if-changed={}", path.display());
    let engine = std::fs::read_to_string(&path).expect("read the engine manifest");
    let line = engine
        .lines()
        .find(|line| line.starts_with("kuna-cli "))
        .expect("the engine depends on kuna-cli");
    let tag = line
        .split("tag = \"")
        .nth(1)
        .expect("kuna-cli is pinned to a tag");
    let tag = &tag[..tag.find('"').expect("a quoted tag")];
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));
    std::fs::write(out.join("engine"), tag).expect("write the engine build");
}
