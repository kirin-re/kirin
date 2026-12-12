//! Programs for raw images.
//!
//! Each program is built from the regions of the image and their file bytes. It also computes the
//! content identity of a raw image and lists the targets that the engine offers for raw images.

use crate::{Cancellation, Engine, Error, Result};
use kirin_core::{
    bytes::Bytes,
    program::{MemoryBlock, Program, Region},
    raw_image::{RawImage, RawRegion, Target, Targets},
};
use kirin_engine_protocol::{PROTOCOL, Query, Reply};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, path::Path};

// Raw-image targets of one engine build. They are cached in the cache folder.
//
// Listing the targets loads every language of the engine, which takes seconds. The list changes
// only with the engine, so it is reused for the same build.
#[derive(Serialize, Deserialize)]
struct CachedTargets {
    build: String,
    targets: Vec<Target>,
}

impl Engine {
    /// Returns the targets that this engine offers for raw images.
    ///
    /// The list is cached on disk for each engine build.
    ///
    /// # Errors
    ///
    /// Returns the failure of the engine run, or `Error::Cancelled`.
    pub fn raw_targets(&self, cancel: &Cancellation) -> Result<Targets> {
        let path = crate::paths::cache().join("raw-targets.json");
        let build = self.build();
        if let Some(build) = &build
            && let Ok(bytes) = std::fs::read(&path)
            && let Ok(cached) = serde_json::from_slice::<CachedTargets>(&bytes)
            && cached.build == *build
        {
            return Ok(Targets::new(cached.targets));
        }
        let Reply::Targets(targets) = self.query(&Query::Targets, cancel, false)? else {
            return Err(crate::engine::unexpected());
        };
        // A bare `kirin-engine` from the search path cannot be measured. Without a build to key the
        // cache with, its targets are listed each time.
        if let Some(build) = build {
            let cached = CachedTargets { build, targets };
            if let Err(error) = write_cache(&path, &cached) {
                log::warn!(target: "kirin::engine", "Could not cache the raw-image targets: {error}");
            }
            return Ok(Targets::new(cached.targets));
        }
        Ok(Targets::new(targets))
    }

    // Returns a string that identifies the engine build. It is made from the protocol version and
    // from the size and modification time of the executable. Those change when the engine is
    // rebuilt.
    fn build(&self) -> Option<String> {
        let metadata = std::fs::metadata(&self.executable).ok()?;
        let modified = metadata
            .modified()
            .ok()?
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?;
        Some(format!(
            "{PROTOCOL} {} {}",
            metadata.len(),
            modified.as_nanos()
        ))
    }
}

// Replaces the cache at `path` through a temporary file so that no reader sees a partial cache.
fn write_cache(path: &Path, cached: &CachedTargets) -> std::io::Result<()> {
    std::fs::create_dir_all(path.parent().expect("the cache file is in a folder"))?;
    let partial = path.with_extension(format!("json.{}", std::process::id()));
    std::fs::write(&partial, serde_json::to_vec(cached)?)?;
    std::fs::rename(&partial, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&partial);
    })
}

/// Builds the program for the raw image `raw` over the file bytes `bytes`.
///
/// The entry of the program is the start of its first executable region.
///
/// # Errors
///
/// Returns `Error::Engine` if `source_identity` differs from the source recorded in `raw`,
/// and `Error::Unsupported` if the regions do not fit the files they read.
pub(crate) fn inspect(
    path: &Path,
    bytes: &kirin_core::bytes::Bytes,
    source_identity: &str,
    raw: &RawImage,
) -> Result<Program> {
    let others = other_files(raw)?;
    raw.validate_with(bytes.len() as u64, &|id| {
        others.get(id).map(|bytes| bytes.len() as u64)
    })
    .map_err(|e| Error::Unsupported(e.into()))?;
    if raw.source_identity != source_identity {
        return Err(Error::Engine(
            "Raw image source changed; import the file again".into(),
        ));
    }
    let target = raw.target.as_str();
    let regions = &raw.regions;
    let architecture = if target.starts_with("x86:LE:64:") {
        "X86_64"
    } else if target.starts_with("x86:LE:32:") {
        "I386"
    } else {
        target
    };
    let entry = regions
        .iter()
        .find(|region| region.executable)
        .expect("a validated raw image has an executable region")
        .address;
    Ok(Program {
        object_sections: vec![],
        position_independent: false,
        labels: Default::default(),
        // A raw image is only loaded, like any other import. Analysis runs when the user chooses it
        // (`Engine::analyze_raw`).
        analysis: None,
        library_functions: Default::default(),
        identified: Default::default(),
        user_labels: Default::default(),
        peripheral_registers: Default::default(),
        seeds: Default::default(),
        inner_entries: Default::default(),
        types: Default::default(),
        debug: Default::default(),
        raw_image: Some(raw.clone()),
        member: None,
        image: identity(raw)?,
        name: path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
        address_space: "ram".into(),
        architecture: architecture.into(),
        entry,
        language: None,
        // Language identifiers have the form `processor:endian:bits:variant:compiler`.
        layout: kirin_core::data::DataLayout {
            pointer_bytes: match raw.address_bits() {
                Some(bits) if bits > 32 => 8,
                Some(bits) if bits <= 16 => 2,
                _ => 4,
            },
            big_endian: target.split(':').nth(1) == Some("BE"),
        },
        revision: 1,
        analysis_exclusions: vec![],
        evidence: Default::default(),
        linkage: Default::default(),
        overlays: vec![],
        regions: regions
            .iter()
            .map(|region| Region {
                name: region.name.clone(),
                start: region.address,
                length: region.length,
                readable: region.readable,
                writable: region.writable,
                executable: region.executable,
            })
            .collect(),
        memory: memory(raw, regions, bytes, &others)?,
        load_fixups: vec![],
        functions: vec![].into(),
        instructions: Default::default(),
        references: Default::default(),
        data: Default::default(),
    })
}

/// Adds a function named `entry` at `entry` to a loaded raw image if `entry` is set and mapped.
///
/// The function is the only one known until background decoding finds more functions from it and
/// from the seeds.
pub(crate) fn add_entry(program: &mut Program, raw: &RawImage, entry: Option<u64>) {
    if let Some(entry) = entry
        && let Some(end) = program.mapped_end(entry, true)
    {
        program.functions.push(kirin_core::program::Function {
            name: "entry".into(),
            start: entry,
            end,
            blocks: vec![],
            isa: raw.isa.clone(),
            noreturn: false,
            name_source: Default::default(),
        });
    }
}

/// Returns the bytes of every file other than the imported file that the regions read.
///
/// Each file is verified against its content hash.
fn other_files(raw: &RawImage) -> Result<BTreeMap<String, Bytes>> {
    raw.other_sources()
        .into_iter()
        .map(|id| {
            let source = crate::source::by_identity(id, &crate::Cancellation::default())?;
            Ok((id.to_owned(), source.bytes))
        })
        .collect()
}

// Returns the memory blocks of the regions. Each block is a window into its source file and reads
// as zero beyond the file bytes.
//
// Regions that are contiguous both in memory and in the file are merged into one block, so that a
// file split into regions is mapped once.
fn memory(
    raw: &RawImage,
    regions: &[RawRegion],
    primary: &Bytes,
    others: &BTreeMap<String, Bytes>,
) -> Result<Vec<MemoryBlock>> {
    let mut blocks: Vec<MemoryBlock> = Vec::new();
    let mut ordered: Vec<_> = regions.iter().collect();
    ordered.sort_by_key(|r| r.address);

    for region in ordered {
        let source = region.other_source(raw);
        let bytes = match source {
            None => primary,
            Some(id) => others.get(id).ok_or_else(|| {
                Error::Unsupported("A region reads a file that is unavailable".into())
            })?,
        };
        let source = source.map(str::to_owned);
        let start = region.address;
        let offset = usize::try_from(region.offset).ok();
        let loaded = usize::try_from(region.file_length()).ok();
        let window = offset
            .zip(loaded)
            .and_then(|(offset, loaded)| bytes.slice(offset..offset.checked_add(loaded)?))
            .ok_or_else(|| Error::Unsupported("Region lies outside the file".into()))?;

        if let Some(last) = blocks.last_mut()
            && last.source == source
            && last.bytes.len() as u64 == last.length
            && last.start + last.length == start
            && last.file_offset + last.length == region.offset
            && let Some(joined) = bytes.slice(
                last.file_offset as usize
                    ..last.file_offset as usize + last.bytes.len() + window.len(),
            )
        {
            last.length += region.length;
            last.bytes = joined;
            continue;
        }
        blocks.push(MemoryBlock {
            start,
            length: region.length,
            file_offset: if window.is_empty() { 0 } else { region.offset },
            source: if window.is_empty() { None } else { source },
            bytes: window,
        });
    }

    Ok(blocks)
}

/// Returns the content identity of `raw`. It is the SHA-256 hash of the serialized form.
///
/// A change to the source or to any setting therefore changes the identity.
pub(crate) fn identity(raw: &RawImage) -> Result<String> {
    let mut hash = Sha256::new();
    hash.update(b"kirin.raw-image.v1\0");
    hash.update(serde_json::to_vec(raw)?);
    Ok(format!("sha256:{:x}", hash.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chosen_regions_map_at_their_addresses() {
        let bytes = [0x90u8; 0x40];
        let raw = RawImage {
            target: "x86:LE:64:default:gcc".into(),
            isa: None,
            source_identity: format!("sha256:{:x}", Sha256::digest(bytes)),
            regions: vec![
                RawRegion::file("code", 0, 0x30, 0x8000),
                RawRegion {
                    writable: true,
                    executable: false,
                    ..RawRegion::file("data", 0x30, 0x10, 0x8030)
                },
            ],
        };
        let program = inspect(
            Path::new("fw.bin"),
            &bytes.to_vec().into(),
            &raw.source_identity,
            &raw,
        )
        .unwrap();
        let regions: Vec<_> = program
            .regions
            .iter()
            .map(|r| (r.name.as_str(), r.start, r.length, r.writable, r.executable))
            .collect();
        assert_eq!(
            regions,
            [
                ("code", 0x8000, 0x30, false, true),
                ("data", 0x8030, 0x10, true, false)
            ]
        );
        assert_eq!(program.memory.len(), 1);
        program.check().unwrap();

        // The image is loaded but not analyzed, so nothing is classified.
        assert!(program.analysis.is_none() && program.functions.is_empty());
        let mut moved = raw.clone();
        moved.regions[1].address = 0x9000;
        assert_ne!(identity(&moved).unwrap(), identity(&raw).unwrap());
    }

    #[test]
    fn regions_from_other_files_need_those_files_and_change_identity() {
        let dir = tempfile::tempdir().unwrap();
        let primary = [0x90u8; 0x20];
        let second_path = dir.path().join("rom.bin");
        std::fs::write(&second_path, [0x11u8, 0x22, 0x33, 0x44]).unwrap();
        let cancel = crate::Cancellation::default();
        let second = crate::source::identity(&second_path, &cancel).unwrap();
        let mut raw = RawImage::whole_file(
            "x86:LE:64:default:gcc",
            &format!("sha256:{:x}", Sha256::digest(primary)),
            0x8000,
            0x20,
        );
        raw.regions.push(RawRegion {
            executable: false,
            source: Some(second.clone()),
            ..RawRegion::file("rom", 1, 2, 0x9000)
        });
        let bytes: Bytes = primary.to_vec().into();

        // The second file is not registered under this test's identity, so it is unavailable.
        let unknown = {
            let mut raw = raw.clone();
            raw.regions[1].source = Some(format!("sha256:{}", "0".repeat(64)));
            raw
        };
        assert!(inspect(Path::new("fw"), &bytes, &raw.source_identity, &unknown).is_err());
        crate::source::register(&second, &second_path);
        let program = inspect(Path::new("fw"), &bytes, &raw.source_identity, &raw).unwrap();
        let rom = program.memory.iter().find(|m| m.start == 0x9000).unwrap();
        assert_eq!(rom.bytes.as_ref(), [0x22, 0x33]);
        assert_eq!(rom.source.as_deref(), Some(second.as_str()));
        assert_eq!(rom.file_offset, 1);
        let code = program.memory.iter().find(|m| m.start == 0x8000).unwrap();
        assert_eq!(code.source, None);

        // The same layout over the imported file is a different image.
        let mut same_file = raw.clone();
        same_file.regions[1].source = None;
        assert_ne!(identity(&same_file).unwrap(), identity(&raw).unwrap());

        // Bytes past the end of the second file are refused.
        let mut beyond = raw.clone();
        beyond.regions[1].length = 8;
        assert!(inspect(Path::new("fw"), &bytes, &raw.source_identity, &beyond).is_err());
    }
}
