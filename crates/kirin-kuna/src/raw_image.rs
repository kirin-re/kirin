//! A raw image's interpretation as a program: its regions, backing and identity.
use crate::{Error, Result};
use kirin_domain::{
    bytes::Bytes,
    program::{MemoryBlock, Program, Region},
    raw_image::{RawImage, RawRegion},
};
use sha2::{Digest, Sha256};
use std::path::Path;

pub(crate) fn inspect(
    path: &Path,
    bytes: &kirin_domain::bytes::Bytes,
    source_identity: &str,
    raw: &RawImage,
) -> Result<(Program, u64)> {
    raw.validate(bytes.len() as u64)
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
            types: Default::default(),
            raw_image: Some(raw.clone()),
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
            memory: memory(raw, &regions, bytes)?,
            functions: vec![],
            instructions: vec![],
            data: vec![],
        },
        raw.entry,
    ))
}

/// Byte backing for each region: a window into the source, zero beyond its
/// file bytes. Regions that continue each other in memory and in the file
/// share one block, so a file partition keeps one mapping.
fn memory(raw: &RawImage, regions: &[RawRegion], bytes: &Bytes) -> Result<Vec<MemoryBlock>> {
    let mut blocks: Vec<MemoryBlock> = Vec::new();
    let mut ordered: Vec<_> = regions.iter().collect();
    ordered.sort_by_key(|r| r.start(raw.base));
    for region in ordered {
        let start = region.start(raw.base);
        let offset = usize::try_from(region.offset).ok();
        let loaded = usize::try_from(region.file_length()).ok();
        let window = offset
            .zip(loaded)
            .and_then(|(offset, loaded)| bytes.slice(offset..offset.checked_add(loaded)?))
            .ok_or_else(|| Error::Unsupported("Region lies outside the file".into()))?;
        if let Some(last) = blocks.last_mut()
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
        };
        let raw = RawImage {
            target: "x86:LE:64:default:gcc".into(),
            isa: None,
            base: 0x8000,
            entry: 0x8000,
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
}
