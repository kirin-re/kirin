//! Loading of linked containers (ELF, PE, and Mach-O) before engine analysis.
//!
//! Parses container headers, maps segments into program memory, and populates initial linkage,
//! data symbols, and engine-discovered strings.

use super::malformed;
use crate::{Error, Result};
use kirin_core::bytes::Bytes;
use kirin_core::note::Unsupported;
use kirin_core::program::{MemoryBlock, Program, Region};
use object::{Object, ObjectSegment, SegmentFlags};
use sha2::{Digest, Sha256};
use std::path::Path;

/// Reads the linked container in `bytes` into a program without analysis.
///
/// Memory blocks are windows into `bytes`, not copies.
pub fn inspect(path: &Path, bytes: &Bytes) -> Result<Program> {
    let object = object::File::parse(&**bytes).map_err(|e| {
        Error::Unsupported(Unsupported::UnknownContainer {
            detail: e.to_string(),
        })
    })?;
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
                .map_err(|error| malformed(format!("Invalid segment bytes: {error}")))?;
            let initialized = data
                .len()
                .min(usize::try_from(segment.size()).unwrap_or(usize::MAX));

            // The block is a window into the shared source. A zero-filled segment has an
            // empty slice whose pointer need not lie in the file, so the offset is not
            // computed from it.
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
                    .ok_or_else(|| malformed("Invalid segment bytes"))?,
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
    // Thumb mode is encoded in bit 0 of the entry address. Function symbols use the same encoding.
    let entry = match object.architecture() {
        object::Architecture::Arm => object.entry() & !1,
        _ => object.entry(),
    };
    let program = Program {
        object_sections: vec![],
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
        entry,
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
        data: Default::default(),
    };

    if program.regions.is_empty() {
        return Err(Error::Unsupported(Unsupported::NoMappedSegments));
    }
    program.check().map_err(malformed)?;
    Ok(program)
}

/// Adds the engine string inventory to `program` as defined string data.
///
/// Strings in executable regions, overlapping strings, and unterminated UTF-16 runs are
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
            // Pure ASCII reads the same either way, so the plainer type is used.
            Encoding::Utf8 if string.text.is_ascii() => Encoding::Ascii,
            // Unterminated UTF-16 runs are skipped. Without a terminator they are usually byte
            // tables rather than text.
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

        // Program memory also contains relocated object bytes and raw image regions, so the bytes
        // are read from it.
        if let Some(raw) = program.read(string.address..end) {
            let raw = &raw[..];
            let kind = kirin_core::data::DataType::String(encoding);
            std::sync::Arc::make_mut(&mut program.data).push(DefinedData {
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

/// Returns `true` if the file at `path` starts with a header that the `object` crate reads.
pub fn has_header(path: &Path) -> Result<bool> {
    let file = std::fs::File::open(path)?;
    let cache = object::read::ReadCache::new(file);
    Ok(object::FileKind::parse(&cache).is_ok())
}

#[cfg(test)]
mod tests {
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
