//! Reads object container metadata (ELF, PE, Mach-O) before engine analysis.

use crate::{Error, Result};
use kirin_core::bytes::Bytes;
use kirin_core::program::{MemoryBlock, Program, Region};
use object::{Object, ObjectSegment, SegmentFlags};
use sha2::{Digest, Sha256};
use std::path::Path;

/// Reads the container in `bytes` into a program without analysis and returns its entry.
///
/// `bytes` start at `offset` in the source file, which is nonzero for an archive member.
/// Memory blocks are windows into `bytes`, not copies.
pub fn inspect_at(path: &Path, bytes: &Bytes, offset: u64) -> Result<(Program, u64)> {
    let object = object::File::parse(&**bytes)
        .map_err(|e| Error::Unsupported(format!("Unsupported binary container: {e}")))?;
    if crate::load::relocatable::is_relocatable(&object) {
        return relocatable(path, bytes, offset, &object);
    }
    let mut regions = Vec::new();
    let mut overlays = Vec::new();
    let mut memory = Vec::new();

    if object.format() == object::BinaryFormat::Elf {
        (regions, memory, overlays) = crate::load::segment_memory::elf(&object, bytes)?;
    } else if object.format() == object::BinaryFormat::MachO {
        (regions, memory, overlays) = crate::load::segment_memory::macho(&object, bytes)?;
    } else {
        for (index, segment) in object.segments().enumerate() {
            if segment.size() == 0 {
                continue;
            }
            let executable = match segment.flags() {
                SegmentFlags::Elf { p_flags } => p_flags & object::elf::PF_X != 0,
                SegmentFlags::Coff { characteristics } => {
                    characteristics & object::pe::IMAGE_SCN_MEM_EXECUTE != 0
                }
                _ => false,
            };
            let name = segment
                .name()
                .ok()
                .flatten()
                .filter(|name| !name.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| format!("Segment {index}"));
            let data = segment
                .data()
                .map_err(|error| Error::Unsupported(format!("Invalid segment bytes: {error}")))?;
            let initialized = data
                .len()
                .min(usize::try_from(segment.size()).unwrap_or(usize::MAX));

            // The block is a window into the shared source. A zero-filled segment has an
            // empty slice that need not point into the file, so its pointer is not used to
            // compute an offset.
            let offset = if initialized == 0 {
                0
            } else {
                data.as_ptr() as usize - bytes.as_ptr() as usize
            };
            memory.push(MemoryBlock {
                start: segment.address(),
                length: segment.size(),
                file_offset: segment.file_range().0,
                source: None,
                bytes: bytes
                    .slice(offset..offset + initialized)
                    .ok_or_else(|| Error::Unsupported("Invalid segment bytes".into()))?,
            });
            regions.push(Region {
                name,
                start: segment.address(),
                length: segment.size(),
                readable: match segment.flags() {
                    SegmentFlags::Coff { characteristics } => {
                        characteristics & object::pe::IMAGE_SCN_MEM_READ != 0
                    }
                    _ => false,
                },
                writable: match segment.flags() {
                    SegmentFlags::Coff { characteristics } => {
                        characteristics & object::pe::IMAGE_SCN_MEM_WRITE != 0
                    }
                    _ => false,
                },
                executable,
            });
        }
    }
    regions.sort_by_key(|r| r.start);

    let pointer_bytes = if object.is_64() { 8 } else { 4 };
    let evidence = crate::load::data_evidence::collect(&object);
    let linkage = crate::load::linkage::collect(&object);
    let program = Program {
        relocatable: false,
        position_independent: object.format() == object::BinaryFormat::Elf
            && object.kind() == object::ObjectKind::Dynamic,
        labels: Default::default(),
        analysis: None,
        library_functions: Default::default(),
        identified: Default::default(),
        user_labels: Default::default(),
        peripheral_registers: Default::default(),
        seeds: Default::default(),
        inner_entries: Default::default(),
        types: Default::default(),
        debug: Default::default(),
        raw_image: None,
        member: None,
        image: format!("sha256:{:x}", Sha256::digest(bytes)),
        name: path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
        address_space: "ram".into(),
        architecture: format!("{:?}", object.architecture()),
        language: None,
        layout: kirin_core::data::DataLayout {
            pointer_bytes: pointer_bytes as u8,
            big_endian: !object.is_little_endian(),
        },
        revision: 1,
        analysis_exclusions: vec![],
        regions,
        overlays,
        memory,
        load_fixups: vec![],
        evidence,
        linkage,
        functions: vec![].into(),
        instructions: Default::default(),
        references: Default::default(),
        data: vec![],
    };

    if program.regions.is_empty() {
        return Err(Error::Unsupported(
            "This container has no supported mapped segments".into(),
        ));
    }
    program
        .listing()
        .map_err(|e| Error::Unsupported(e.into()))?;

    // The entry of a Thumb program carries the mode in bit 0, as its function symbols do.
    let entry = match object.architecture() {
        object::Architecture::Arm => object.entry() & !1,
        _ => object.entry(),
    };
    Ok((program, entry))
}

// Reads a relocatable object in the engine layout. Its bytes are the file bytes until the
// engine-relocated bytes replace them.
fn relocatable(
    path: &Path,
    bytes: &Bytes,
    offset: u64,
    object: &object::File,
) -> Result<(Program, u64)> {
    let layout = crate::load::relocatable::layout(object)?;
    let (regions, memory, evidence, linkage) =
        crate::load::relocatable::inspect(object, bytes, offset, &layout)?;
    let pointer_bytes = if object.is_64() { 8 } else { 4 };
    let entry = regions
        .iter()
        .find(|region| region.executable)
        .map_or(crate::load::relocatable::BASE, |region| region.start);
    let program = Program {
        relocatable: false,
        position_independent: false,
        labels: Default::default(),
        analysis: None,
        library_functions: Default::default(),
        identified: Default::default(),
        user_labels: Default::default(),
        peripheral_registers: Default::default(),
        seeds: Default::default(),
        inner_entries: Default::default(),
        types: Default::default(),
        debug: Default::default(),
        raw_image: None,
        member: None,
        image: format!("sha256:{:x}", Sha256::digest(&**bytes)),
        name: path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
        address_space: "ram".into(),
        architecture: format!("{:?}", object.architecture()),
        language: None,
        layout: kirin_core::data::DataLayout {
            pointer_bytes: pointer_bytes as u8,
            big_endian: !object.is_little_endian(),
        },
        revision: 1,
        analysis_exclusions: vec![],
        regions,
        overlays: vec![],
        memory,
        load_fixups: vec![],
        evidence,
        linkage,
        functions: vec![].into(),
        instructions: Default::default(),
        references: Default::default(),
        data: vec![],
    };
    program
        .listing()
        .map_err(|e| Error::Unsupported(e.into()))?;

    Ok((program, entry))
}

/// Adds the engine string inventory to `program` as defined string data.
///
/// Strings in executable regions, overlapping strings and unterminated UTF-16 runs are
/// skipped.
pub fn add_strings(
    program: &mut Program,
    mut strings: Vec<kirin_engine_protocol::FoundString>,
) -> Result<()> {
    use kirin_core::{
        data::{Encoding, StringEvidence},
        program::DefinedData,
    };
    strings.sort_by_key(|s| s.address);
    let mut previous_end = 0;

    for string in strings {
        let Some(end) = string.address.checked_add(string.byte_length) else {
            continue;
        };
        let encoding = match string.encoding {
            // Pure ASCII reads the same either way, so it keeps the plainer type.
            Encoding::Utf8 if string.text.is_ascii() => Encoding::Ascii,
            // Short unterminated wide runs are mostly byte tables.
            Encoding::Utf16 if !string.nul_terminated => continue,
            encoding => encoding,
        };

        if string.byte_length == 0 || string.address < previous_end {
            continue;
        }

        if !program
            .regions
            .iter()
            .any(|r| !r.executable && r.contains(string.address) && r.contains(end - 1))
        {
            continue;
        }

        // Bytes come from program memory, which also holds relocated object bytes and raw
        // image regions.
        if let Some(raw) = program.read(string.address..end) {
            let raw = &raw[..];
            let kind = kirin_core::data::DataType::String(encoding);
            program.data.push(DefinedData {
                address: string.address,
                bytes: raw.to_vec(),
                label: kind.label(string.address),
                display: kind.display(raw, program.layout, &program.types),
                kind,
            });
            program.evidence.strings.push(StringEvidence {
                address: string.address,
                length: string.byte_length,
                encoding,
            });
            previous_end = end;
        }
    }

    Ok(())
}

/// Returns `true` if the file at `path` starts with a header that the object reader knows.
pub fn has_header(path: &Path) -> Result<bool> {
    let file = std::fs::File::open(path)?;
    let cache = object::read::ReadCache::new(file);
    Ok(object::FileKind::parse(&cache).is_ok())
}

#[cfg(test)]
mod header_tests {
    #[test]
    fn headers_are_recognized_and_headerless_bytes_are_not() {
        let dir = tempfile::tempdir().unwrap();
        let raw = dir.path().join("firmware.bin");
        std::fs::write(&raw, [0x10, 0xb5, 0x04, 0x46, 0x00, 0x20, 0x10, 0xbd]).unwrap();
        assert!(!super::has_header(&raw).unwrap());
        let empty = dir.path().join("empty.bin");
        std::fs::write(&empty, []).unwrap();
        assert!(!super::has_header(&empty).unwrap());
        let elf = std::env::current_exe().unwrap();
        assert!(super::has_header(&elf).unwrap());
    }
}
