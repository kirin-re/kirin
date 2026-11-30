//! A raw image's interpretation as a program: its regions, backing and identity.
use crate::{Error, Result};
use kirin_domain::{
    bytes::Bytes,
    program::{MemoryBlock, Program, Region},
    raw_image::{RawImage, RawRegion},
};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, path::Path};

pub(crate) fn inspect(
    path: &Path,
    bytes: &kirin_domain::bytes::Bytes,
    source_identity: &str,
    raw: &RawImage,
) -> Result<(Program, u64)> {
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
    let (target, _) = raw
        .target_settings()
        .map_err(|e| Error::Unsupported(e.into()))?;
    let regions = raw.mapped_regions(bytes.len() as u64);
    let architecture = if target.starts_with("x86:LE:64:") {
        "X86_64"
    } else if target.starts_with("x86:LE:32:") {
        "I386"
    } else {
        target
    };
    Ok((
        Program {
            relocatable: false,
            labels: Default::default(),
            // A raw image grows from its entry and seeds in the background;
            // the import wizard is its analysis choice.
            analysis: Some(Default::default()),
            library_functions: Default::default(),
            identified: Default::default(),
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
            // Language identifiers are `processor:endian:bits:variant:compiler`.
            layout: kirin_domain::data::DataLayout {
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
                    start: region.start(raw.base),
                    length: region.length,
                    readable: region.readable,
                    writable: region.writable,
                    executable: region.executable,
                })
                .collect(),
            memory: memory(raw, &regions, bytes, &others)?,
            functions: vec![].into(),
            instructions: vec![],
            data: vec![],
        },
        raw.entry,
    ))
    .map(|(mut program, entry)| {
        // The entry is the only function known before analysis grows from
        // it; without one, the image opens unanalysed.
        let opens_at = entry
            .or_else(|| {
                program
                    .regions
                    .iter()
                    .find(|r| r.executable)
                    .map(|r| r.start)
            })
            .or_else(|| program.regions.iter().map(|r| r.start).min())
            .unwrap_or(raw.base);
        if let Some(entry) = entry
            && let Some(end) = program.mapped_end(entry, true)
        {
            program.functions.push(kirin_domain::program::Function {
                name: "entry".into(),
                start: entry,
                end,
                blocks: vec![],
                isa: raw.isa.clone(),
                noreturn: false,
                name_source: Default::default(),
            });
        }
        (program, opens_at)
    })
}

/// Byte backing for each region: a window into the source, zero beyond its
/// file bytes. Regions that continue each other in memory and in the file
/// share one block, so a file partition keeps one mapping.
/// The bytes of every other file the image's regions read, verified.
pub(crate) fn other_files(raw: &RawImage) -> Result<BTreeMap<String, Bytes>> {
    raw.other_sources()
        .into_iter()
        .map(|id| {
            let source = crate::source::by_identity(id, &crate::Cancellation::default())?;
            Ok((id.to_owned(), source.bytes))
        })
        .collect()
}

fn memory(
    raw: &RawImage,
    regions: &[RawRegion],
    primary: &Bytes,
    others: &BTreeMap<String, Bytes>,
) -> Result<Vec<MemoryBlock>> {
    let mut blocks: Vec<MemoryBlock> = Vec::new();
    let mut ordered: Vec<_> = regions.iter().collect();
    ordered.sort_by_key(|r| r.start(raw.base));
    for region in ordered {
        let source = region.other_source(raw);
        let bytes = match source {
            None => primary,
            Some(id) => others.get(id).ok_or_else(|| {
                Error::Unsupported("A region reads a file that is unavailable".into())
            })?,
        };
        let source = source.map(str::to_owned);
        let start = region.start(raw.base);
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
    fn chosen_regions_map_relative_to_the_base() {
        let bytes = [0x90u8; 0x40];
        let region = |name: &str, offset, length, executable: bool| RawRegion {
            name: name.into(),
            offset,
            length,
            readable: true,
            writable: !executable,
            executable,
            address: None,
            initialized: None,
            source: None,
        };
        let raw = RawImage {
            target: "x86:LE:64:default:gcc".into(),
            isa: None,
            base: 0x8000,
            entry: Some(0x8000),
            block_name: "code".into(),
            writable: false,
            source_identity: format!("sha256:{:x}", Sha256::digest(bytes)),
            regions: vec![
                region("code", 0, 0x30, true),
                region("data", 0x30, 0x10, false),
            ],
        };
        let (program, _) = inspect(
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
        program.listing().unwrap();
        let mut legacy = raw.clone();
        legacy.regions.clear();
        assert_ne!(identity(&legacy).unwrap(), identity(&raw).unwrap());
    }

    #[test]
    fn regions_from_other_files_need_those_files_and_change_identity() {
        let dir = tempfile::tempdir().unwrap();
        let primary = [0x90u8; 0x20];
        let second_path = dir.path().join("rom.bin");
        std::fs::write(&second_path, [0x11u8, 0x22, 0x33, 0x44]).unwrap();
        let cancel = crate::Cancellation::default();
        let second = crate::source::identity(&second_path, &cancel).unwrap();
        let region = |name: &str, offset, length, address, source: Option<&str>| RawRegion {
            name: name.into(),
            offset,
            length,
            readable: true,
            writable: false,
            executable: source.is_none(),
            address,
            initialized: None,
            source: source.map(str::to_owned),
        };
        let raw = RawImage {
            target: "x86:LE:64:default:gcc".into(),
            isa: None,
            base: 0x8000,
            entry: Some(0x8000),
            block_name: "code".into(),
            writable: false,
            source_identity: format!("sha256:{:x}", Sha256::digest(primary)),
            regions: vec![
                region("code", 0, 0x20, None, None),
                region("rom", 1, 2, Some(0x9000), Some(&second)),
            ],
        };
        let bytes: Bytes = primary.to_vec().into();
        // Unregistered (in this test's identity), the second file is unavailable.
        let unknown = {
            let mut raw = raw.clone();
            raw.regions[1].source = Some(format!("sha256:{}", "0".repeat(64)));
            raw
        };
        assert!(inspect(Path::new("fw"), &bytes, &raw.source_identity, &unknown).is_err());
        crate::source::register(&second, &second_path);
        let (program, _) = inspect(Path::new("fw"), &bytes, &raw.source_identity, &raw).unwrap();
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
        // Bytes past the second file's end are refused.
        let mut beyond = raw.clone();
        beyond.regions[1].length = 8;
        assert!(inspect(Path::new("fw"), &bytes, &raw.source_identity, &beyond).is_err());
    }
}
