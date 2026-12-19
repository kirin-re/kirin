//! SLEIGH specification installation and custom-ISA overlay.
//!
//! At startup, the engine ensures `KUNA_SPECS` points to a usable spec tree:
//!
//! - If `KUNA_SPECS` is already set and non-empty, it is left untouched.
//! - If `KIRIN_SPECS_DIRS` is unset or empty, the embedded `kirin-specs` tree is unpacked into the
//!   user cache and used directly.
//! - If `KIRIN_SPECS_DIRS` lists one or more directories, an overlay directory combines the
//!   built-in processors with the custom ones in the `Ghidra/Processors` and `Ghidra/contrib`
//!   layout that Kuna scans. Any `.slaspec` in a custom language directory whose `.sla` is missing
//!   or older than the `.slaspec` or `.sinc` sources is compiled with `kuna-slacomp` into the
//!   overlay without modifying the source directory.

use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const COMPLETE_MARKER: &str = ".complete";

/// Ensures `KUNA_SPECS` points to the embedded specs, optionally overlaid with `KIRIN_SPECS_DIRS`.
///
/// # Safety
///
/// Must be called before spawning any threads so that `std::env::set_var` cannot race with
/// concurrent environment reads.
///
/// # Errors
///
/// Returns an error if the embedded specs cannot be unpacked, staging fails, or a custom `.slaspec`
/// fails to compile.
pub fn install() -> Result<(), String> {
    if std::env::var_os("KUNA_SPECS").is_some_and(|value| !value.is_empty()) {
        return Ok(());
    }
    let builtin = kuna_cli::kirin::unpack_specs(kirin_specs::ID, kirin_specs::FILES)?;
    let custom_dirs = configured_dirs();
    let root = if custom_dirs.is_empty() {
        builtin
    } else {
        ensure_overlay(&builtin, &custom_dirs)?
    };
    // SAFETY: called at startup before any other thread exists.
    unsafe { std::env::set_var("KUNA_SPECS", root) };
    Ok(())
}

fn configured_dirs() -> Vec<PathBuf> {
    let Some(raw) = std::env::var_os("KIRIN_SPECS_DIRS") else {
        return Vec::new();
    };
    std::env::split_paths(&raw)
        .filter(|path| !path.as_os_str().is_empty() && path.is_dir())
        .collect()
}

fn ensure_overlay(builtin: &Path, custom_dirs: &[PathBuf]) -> Result<PathBuf, String> {
    let cache_parent = builtin
        .parent()
        .ok_or_else(|| format!("unexpected built-in spec root: {}", builtin.display()))?;
    let digest = overlay_digest(kirin_specs::ID, custom_dirs)?;
    let overlay = cache_parent.join(format!("overlay-{digest:016x}"));
    if overlay.join(COMPLETE_MARKER).is_file() {
        return Ok(overlay);
    }

    let staging = cache_parent.join(format!("overlay-{digest:016x}.tmp-{}", std::process::id()));
    let _ = fs::remove_dir_all(&staging);
    let result = build_overlay(builtin, custom_dirs, &staging)
        .and_then(|()| {
            fs::write(staging.join(COMPLETE_MARKER), b"")
                .map_err(|error| format!("cannot finalize spec overlay: {error}"))
        })
        .and_then(|()| match fs::rename(&staging, &overlay) {
            Ok(()) => Ok(()),
            // Another engine process may have finished building the same overlay concurrently.
            Err(_) if overlay.join(COMPLETE_MARKER).is_file() => {
                let _ = fs::remove_dir_all(&staging);
                Ok(())
            }
            Err(error) => Err(format!(
                "cannot move spec overlay {} into place: {error}",
                staging.display()
            )),
        });
    if result.is_err() {
        let _ = fs::remove_dir_all(&staging);
    }
    result.map(|()| overlay)
}

fn overlay_digest(builtin_id: &str, custom_dirs: &[PathBuf]) -> Result<u64, String> {
    let mut hasher = DefaultHasher::new();
    builtin_id.hash(&mut hasher);
    for dir in custom_dirs {
        let canonical = fs::canonicalize(dir).unwrap_or_else(|_| dir.clone());
        canonical.hash(&mut hasher);
        let mut entries = Vec::new();
        collect_fingerprints(dir, dir, &mut entries)?;
        entries.sort();
        entries.hash(&mut hasher);
    }
    Ok(hasher.finish())
}

fn collect_fingerprints(
    root: &Path,
    dir: &Path,
    out: &mut Vec<(PathBuf, u64, u128)>,
) -> Result<(), String> {
    let read = fs::read_dir(dir)
        .map_err(|error| format!("cannot read spec directory {}: {error}", dir.display()))?;
    for entry in read {
        let entry =
            entry.map_err(|error| format!("cannot read entry in {}: {error}", dir.display()))?;
        let path = entry.path();
        let meta = entry
            .metadata()
            .map_err(|error| format!("cannot stat {}: {error}", path.display()))?;
        if meta.is_dir() {
            collect_fingerprints(root, &path, out)?;
        } else if meta.is_file() {
            let rel = path.strip_prefix(root).unwrap_or(&path).to_path_buf();
            let modified = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_nanos());
            out.push((rel, meta.len(), modified));
        }
    }
    Ok(())
}

fn build_overlay(builtin: &Path, custom_dirs: &[PathBuf], staging: &Path) -> Result<(), String> {
    let processors = staging.join("Ghidra").join("Processors");
    let contrib = staging.join("Ghidra").join("contrib");
    fs::create_dir_all(&processors)
        .map_err(|error| format!("cannot create {}: {error}", processors.display()))?;
    fs::create_dir_all(&contrib)
        .map_err(|error| format!("cannot create {}: {error}", contrib.display()))?;

    link_children(&builtin.join("Ghidra").join("Processors"), &processors)?;
    let builtin_contrib = builtin.join("Ghidra").join("contrib");
    if builtin_contrib.is_dir() {
        link_children(&builtin_contrib, &contrib)?;
    }

    let mut language_dirs = Vec::new();
    for (index, dir) in custom_dirs.iter().enumerate() {
        stage_custom_dir(dir, index, &contrib, &mut language_dirs)?;
    }

    for lang_dir in &language_dirs {
        compile_missing_slaspecs(lang_dir)?;
    }
    Ok(())
}

fn link_children(src_dir: &Path, dst_dir: &Path) -> Result<(), String> {
    let read = fs::read_dir(src_dir)
        .map_err(|error| format!("cannot read {}: {error}", src_dir.display()))?;
    for entry in read {
        let entry = entry
            .map_err(|error| format!("cannot read entry in {}: {error}", src_dir.display()))?;
        let src = entry.path();
        let dst = dst_dir.join(entry.file_name());
        link_or_copy(&src, &dst)?;
    }
    Ok(())
}

#[cfg(unix)]
fn link_or_copy(src: &Path, dst: &Path) -> Result<(), String> {
    std::os::unix::fs::symlink(src, dst).map_err(|error| {
        format!(
            "cannot link {} to {}: {error}",
            src.display(),
            dst.display()
        )
    })
}

#[cfg(not(unix))]
fn link_or_copy(src: &Path, dst: &Path) -> Result<(), String> {
    copy_recursive(src, dst)
}

fn stage_custom_dir(
    dir: &Path,
    index: usize,
    contrib: &Path,
    language_dirs: &mut Vec<PathBuf>,
) -> Result<(), String> {
    let structured_roots = [
        dir.join("Ghidra").join("Processors"),
        dir.join("Ghidra").join("contrib"),
        dir.join("Processors"),
        dir.join("contrib"),
    ];
    let mut matched_structured = false;
    for root in structured_roots {
        if !root.is_dir() {
            continue;
        }
        matched_structured = true;
        for entry in fs::read_dir(&root)
            .map_err(|error| format!("cannot read {}: {error}", root.display()))?
        {
            let entry = entry
                .map_err(|error| format!("cannot read entry in {}: {error}", root.display()))?;
            let src = entry.path();
            if !src.is_dir() {
                continue;
            }
            let proc_name = entry.file_name();
            let dst = contrib.join(format!("{}_{index}", proc_name.to_string_lossy()));
            copy_recursive(&src, &dst)?;
            collect_language_dirs(&dst.join("data").join("languages"), language_dirs);
        }
    }
    if matched_structured {
        return Ok(());
    }

    let name = dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "custom".to_owned());
    let proc_dst = contrib.join(format!("{name}_{index}"));
    if dir.join("data").join("languages").is_dir() {
        copy_recursive(dir, &proc_dst)?;
    } else {
        let lang_dst = proc_dst.join("data").join("languages");
        copy_recursive(dir, &lang_dst)?;
    }
    collect_language_dirs(&proc_dst.join("data").join("languages"), language_dirs);
    Ok(())
}

fn collect_language_dirs(languages: &Path, out: &mut Vec<PathBuf>) {
    if !languages.is_dir() {
        return;
    }
    out.push(languages.to_path_buf());
    if let Ok(read) = fs::read_dir(languages) {
        for entry in read.flatten() {
            let path = entry.path();
            if path.is_dir() {
                out.push(path);
            }
        }
    }
}

fn copy_recursive(src: &Path, dst: &Path) -> Result<(), String> {
    if src.is_dir() {
        fs::create_dir_all(dst)
            .map_err(|error| format!("cannot create {}: {error}", dst.display()))?;
        for entry in
            fs::read_dir(src).map_err(|error| format!("cannot read {}: {error}", src.display()))?
        {
            let entry = entry
                .map_err(|error| format!("cannot read entry in {}: {error}", src.display()))?;
            copy_recursive(&entry.path(), &dst.join(entry.file_name()))?;
        }
    } else if src.is_file() {
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
        }
        fs::copy(src, dst).map_err(|error| {
            format!(
                "cannot copy {} to {}: {error}",
                src.display(),
                dst.display()
            )
        })?;
    }
    Ok(())
}

fn compile_missing_slaspecs(lang_dir: &Path) -> Result<(), String> {
    let mut slaspecs = Vec::new();
    let mut newest_sinc: Option<SystemTime> = None;
    for entry in fs::read_dir(lang_dir)
        .map_err(|error| format!("cannot read {}: {error}", lang_dir.display()))?
    {
        let entry = entry
            .map_err(|error| format!("cannot read entry in {}: {error}", lang_dir.display()))?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        match path.extension().and_then(|ext| ext.to_str()) {
            Some("slaspec") => slaspecs.push(path),
            Some("sinc") => {
                if let Ok(modified) = entry.metadata().and_then(|m| m.modified()) {
                    newest_sinc = Some(newest_sinc.map_or(modified, |prev| prev.max(modified)));
                }
            }
            _ => {}
        }
    }
    slaspecs.sort();

    for slaspec in slaspecs {
        let sla = slaspec.with_extension("sla");
        if !needs_compile(&slaspec, &sla, newest_sinc) {
            continue;
        }
        let mut compiler = kuna_slacomp::SleighCompile::new();
        let code = compiler
            .run_compilation(&slaspec.to_string_lossy(), &sla.to_string_lossy())
            .map_err(|error| {
                format!(
                    "failed to compile SLEIGH spec {}: {error}",
                    slaspec.display()
                )
            })?;
        if code != 0 {
            return Err(format!(
                "failed to compile SLEIGH spec {} (exit code {code})",
                slaspec.display()
            ));
        }
    }
    Ok(())
}

fn needs_compile(slaspec: &Path, sla: &Path, newest_sinc: Option<SystemTime>) -> bool {
    let Ok(sla_time) = fs::metadata(sla).and_then(|m| m.modified()) else {
        return true;
    };
    let spec_newer = fs::metadata(slaspec)
        .and_then(|m| m.modified())
        .is_ok_and(|spec_time| spec_time > sla_time);
    let sinc_newer = newest_sinc.is_some_and(|sinc_time| sinc_time > sla_time);
    spec_newer || sinc_newer
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "kirin-specs-test-{name}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    const MINIMAL_SLASPEC: &str = "\
define endian=little;
define alignment=1;
define space ram type=ram_space size=4 default;
define space register type=register_space size=4;
define register offset=0 size=4 [ r0 r1 sp pc ];
define token opbyte (8)
    op = (0,7)
;
:nop is op=0x00 { }
";

    #[test]
    fn stages_flat_dir_and_compiles_slaspec_without_modifying_source() {
        let src = temp_dir("flat-src");
        let builtin = temp_dir("builtin");
        let staging = temp_dir("staging");
        fs::create_dir_all(builtin.join("Ghidra").join("Processors").join("Dummy")).unwrap();
        fs::write(src.join("mini.slaspec"), MINIMAL_SLASPEC).unwrap();
        fs::write(
            src.join("mini.ldefs"),
            r#"<language_definitions>
  <language processor="Mini" endian="little" size="32" variant="default" version="1.0"
            slafile="mini.sla" processorspec="mini.pspec" id="Mini:LE:32:default">
    <description>Mini 32-bit</description>
    <compiler name="default" spec="mini.cspec" id="default"/>
  </language>
</language_definitions>"#,
        )
        .unwrap();

        build_overlay(&builtin, std::slice::from_ref(&src), &staging).unwrap();

        // Source directory remains untouched (no .sla written there).
        assert!(!src.join("mini.sla").exists());
        // Overlay contains the compiled .sla beside the staged .ldefs.
        let staged_lang = staging
            .join("Ghidra")
            .join("contrib")
            .join(format!("{}_0", src.file_name().unwrap().to_string_lossy()))
            .join("data")
            .join("languages");
        assert!(staged_lang.join("mini.ldefs").is_file());
        assert!(staged_lang.join("mini.sla").is_file());
        assert!(fs::metadata(staged_lang.join("mini.sla")).unwrap().len() > 0);

        let _ = fs::remove_dir_all(src);
        let _ = fs::remove_dir_all(builtin);
        let _ = fs::remove_dir_all(staging);
    }

    #[test]
    fn overlay_digest_changes_when_custom_file_changes() {
        let dir = temp_dir("digest");
        let spec = dir.join("a.slaspec");
        fs::write(&spec, "define endian=little;\n").unwrap();
        let first = overlay_digest("id-1", std::slice::from_ref(&dir)).unwrap();
        let same = overlay_digest("id-1", std::slice::from_ref(&dir)).unwrap();
        assert_eq!(first, same);

        let other_id = overlay_digest("id-2", std::slice::from_ref(&dir)).unwrap();
        assert_ne!(first, other_id);

        fs::write(&spec, "define endian=big;\n").unwrap();
        let changed = overlay_digest("id-1", std::slice::from_ref(&dir)).unwrap();
        assert_ne!(first, changed);

        let _ = fs::remove_dir_all(dir);
    }
}
