//! Writes `$OUT_DIR/engine`, the Kuna build the engine pins, and `$OUT_DIR/protocol`, a
//! hash of the sources that define the messages and of that Kuna build.
//!
//! Kirin and the engine exchange postcard, which is not self-describing, so both
//! sides must be built from the same message definitions. The engine names this
//! hash in its first frame, and Kirin refuses an engine with another one.

use std::path::{Path, PathBuf};

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("read a source directory") {
        let path = entry.expect("directory entry").path();
        if path.is_dir() {
            sources(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

fn main() {
    let manifest =
        PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    // The messages embed kirin-core types, so their definitions count too.
    let roots = [manifest.join("src"), manifest.join("../kirin-core/src")];
    let mut files = Vec::new();
    for root in &roots {
        println!("cargo:rerun-if-changed={}", root.display());
        sources(root, &mut files);
    }
    files.sort();

    // FNV-1a over each file's path relative to its root and its content.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut feed = |bytes: &[u8]| {
        for &b in bytes {
            hash ^= u64::from(b);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    let engine = kuna_tag(&manifest.join("../kirin-engine/Cargo.toml"));
    feed(engine.as_bytes());
    for file in &files {
        let relative = roots
            .iter()
            .find_map(|root| file.strip_prefix(root).ok())
            .expect("file under a root");
        feed(relative.to_string_lossy().as_bytes());
        feed(&std::fs::read(file).expect("read a source file"));
    }
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));
    std::fs::write(out.join("protocol"), format!("{hash:016x}")).expect("write the protocol hash");
    std::fs::write(out.join("engine"), engine).expect("write the engine build");
}

// Returns the Kuna fork tag the engine manifest at `path` depends on.
fn kuna_tag(path: &Path) -> String {
    println!("cargo:rerun-if-changed={}", path.display());
    let manifest = std::fs::read_to_string(path).expect("read the engine manifest");
    let line = manifest
        .lines()
        .find(|line| line.starts_with("kuna-cli "))
        .expect("the engine depends on kuna-cli");
    let tag = line
        .split("tag = \"")
        .nth(1)
        .expect("kuna-cli is pinned to a tag");
    tag[..tag.find('"').expect("a quoted tag")].to_owned()
}
