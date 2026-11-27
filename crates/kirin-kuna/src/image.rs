//! Object container metadata only. Kuna supplies all instruction decoding and analysis.
use crate::{Error, Result};
use kirin_domain::program::{MemoryBlock, Program, Region};
use object::{Object, ObjectSegment, SegmentFlags};
use sha2::{Digest, Sha256};
use std::path::Path;
pub fn inspect(path: &Path, bytes: &[u8]) -> Result<(Program, u64)> {
    let object = object::File::parse(bytes)
        .map_err(|e| Error::Unsupported(format!("Unsupported binary container: {e}")))?;
    let mut regions = Vec::new();
    let mut overlays = Vec::new();
    let mut memory = Vec::new();
    if object.format() == object::BinaryFormat::Elf {
        (regions, memory, overlays) = crate::elf_memory::resolve(&object, bytes)?;
    } else {
        for (index, segment) in object.segments().enumerate() {
            if segment.size() == 0 {
                continue;
            }
            let executable = match segment.flags() {
                SegmentFlags::Elf { p_flags } => p_flags & object::elf::PF_X != 0,
                SegmentFlags::MachO { initprot, .. } => {
                    initprot & object::macho::VM_PROT_EXECUTE != 0
                }
                SegmentFlags::Coff { characteristics } => {
                    characteristics & object::pe::IMAGE_SCN_MEM_EXECUTE != 0
                }
                _ => false,
            };
            // Mach-O's reserved page-zero has no access permissions and is not mapped content.
            if matches!(segment.flags(), SegmentFlags::MachO { initprot: 0, .. }) {
                continue;
            }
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
            memory.push(MemoryBlock {
                start: segment.address(),
                length: segment.size(),
                file_offset: segment.file_range().0,
                bytes: data[..initialized].into(),
            });
            regions.push(Region {
                name,
                start: segment.address(),
                length: segment.size(),
                readable: match segment.flags() {
                    SegmentFlags::MachO { initprot, .. } => {
                        initprot & object::macho::VM_PROT_READ != 0
                    }
                    SegmentFlags::Coff { characteristics } => {
                        characteristics & object::pe::IMAGE_SCN_MEM_READ != 0
                    }
                    _ => false,
                },
                writable: match segment.flags() {
                    SegmentFlags::MachO { initprot, .. } => {
                        initprot & object::macho::VM_PROT_WRITE != 0
                    }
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
    let evidence = crate::data_evidence::collect(&object, bytes, pointer_bytes);
    let program = Program {
        raw_image: None,
        image: format!("sha256:{:x}", Sha256::digest(bytes)),
        name: path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
        address_space: "ram".into(),
        architecture: format!("{:?}", object.architecture()),
        layout: kirin_domain::data::DataLayout {
            pointer_bytes: pointer_bytes as u8,
            big_endian: !object.is_little_endian(),
        },
        revision: 1,
        analysis_exclusions: vec![],
        regions,
        overlays,
        memory,
        evidence,
        functions: vec![],
        instructions: vec![],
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
    Ok((program, object.entry()))
}

pub fn add_strings(
    program: &mut Program,
    bytes: &[u8],
    mut strings: Vec<crate::wire::StringEntry>,
) -> Result<()> {
    use kirin_domain::{
        data::{Encoding, StringEvidence},
        program::DefinedData,
    };
    let object = object::File::parse(bytes).map_err(|e| Error::Protocol(e.to_string()))?;
    strings.sort_by_key(|s| s.address);
    let mut previous_end = 0;
    for string in strings {
        let Some(end) = string.address.checked_add(string.byte_length) else {
            continue;
        };
        let encoding = match string.encoding.as_str() {
            "ascii" | "" => Encoding::Ascii,
            // Short unterminated wide runs are mostly byte tables.
            "utf16" if string.nul_terminated => Encoding::Utf16,
            _ => continue,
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
        let raw = object.segments().find_map(|s| {
            s.data_range(string.address, string.byte_length)
                .ok()
                .flatten()
        });
        if let Some(raw) = raw {
            let kind = kirin_domain::data::DataType::String(encoding);
            program.data.push(DefinedData {
                address: string.address,
                bytes: raw.to_vec(),
                label: kind.label(string.address),
                display: kind.display(raw, program.layout),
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
