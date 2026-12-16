//! Compiling extension components and finding the API version they were built against.
//!
//! Compiling a component takes from a fraction of a second for a small Rust extension to several
//! seconds for one that embeds a language runtime. Each request runs in a new process, so the
//! compiled code is kept in Kirin's cache folder and reused while the component is unchanged.

use kirin_extension_protocol::{Failure, Load};
use sha2::{Digest, Sha256};
use std::path::Path;
use wasmtime::{Config, Engine, component::Component};

/// Package of the extension API, as it appears in the names of a component's imports and
/// exports, such as `kirin:extension/guest@0.1.0`.
const PACKAGE: &str = "kirin:extension/";

/// Creates the engine that compiles and runs extensions.
pub fn engine() -> Engine {
    let mut config = Config::new();
    config.wasm_component_model(true);
    config.wasm_component_model_async(true);
    Engine::new(&config).expect("the extension engine configuration is valid")
}

/// Reads and compiles the component of `load`, or loads its compiled code from the cache.
///
/// # Errors
///
/// Returns `Failure::Load` if the component cannot be read or compiled.
pub fn load(engine: &Engine, load: &Load) -> Result<Component, Failure> {
    let bytes = std::fs::read(&load.component)
        .map_err(|e| Failure::Load(format!("Cannot read {}: {e}", load.component.display())))?;
    let cached = load
        .cache
        .join(format!("{:x}.cwasm", Sha256::digest(&bytes)));
    // SAFETY: Only Kirin and this process write the cache folder, and only with the output of
    // `Engine::precompile_component`. Wasmtime checks that the cached code was compiled by the
    // same Wasmtime version with the same configuration, and returns an error otherwise. Code
    // that an extension ships precompiled is never loaded, because it is not verified.
    if let Ok(component) = unsafe { Component::deserialize_file(engine, &cached) } {
        return Ok(component);
    }
    let compiled = engine
        .precompile_component(&bytes)
        .map_err(|e| Failure::Load(format!("{e:#}")))?;
    store(&cached, &compiled);
    // SAFETY: `compiled` was just produced by `precompile_component` on this engine.
    unsafe { Component::deserialize(engine, &compiled) }
        .map_err(|e| Failure::Load(format!("{e:#}")))
}

// Writes compiled code to the cache. A failure only costs the next run a compilation, so it is
// logged and otherwise ignored. The file is written under a temporary name and renamed, so a
// concurrent run never reads a partial file.
fn store(path: &Path, compiled: &[u8]) {
    let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
    let written = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&temporary, compiled))
        .and_then(|()| std::fs::rename(&temporary, path));
    if let Err(error) = written {
        eprintln!("Cannot cache {}: {error}", path.display());
        let _ = std::fs::remove_file(&temporary);
    }
}

/// Returns the API version that `component` exports `guest` for, such as `0.1.0`.
///
/// # Errors
///
/// Returns `Failure::Unsupported` if the component exports no `guest` interface of the API.
pub fn api_version(engine: &Engine, component: &Component) -> Result<String, Failure> {
    let export = format!("{PACKAGE}extension@");
    component
        .component_type()
        .exports(engine)
        .find_map(|(name, _)| name.strip_prefix(&export).map(str::to_owned))
        .ok_or_else(|| {
            Failure::Unsupported(format!("The component does not export {export}<version>"))
        })
}
