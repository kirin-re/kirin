//! Choice of what the engine reads for a program in each run.
//!
//! - Most programs are read from their own file.
//! - A raw image is read through its memory map.
//! - Decoding a linked program reads a memory map of its executable memory (`decode_input`).

use super::memory_map;
use crate::{Cancellation, Error, Result};
use kirin_core::{note::Unsupported, raw_image::RawRegion};
use kirin_engine_protocol::Input;
use std::path::Path;

/// Returns the engine input for `program`, loaded from `source`.
///
/// A program without a raw image is read from its file, selecting its archive member if it has
/// one. A raw image is read through its memory map.
pub(crate) fn for_program(
    source: &Path,
    program: &kirin_core::program::Program,
    cancel: &Cancellation,
) -> Result<Input> {
    let mut input = match &program.raw_image {
        None => container(
            source,
            program
                .member
                .as_ref()
                .map(|member| member.selector.as_str()),
        ),
        Some(raw) => {
            let mut input = Input::file(source);
            let length = std::fs::metadata(source)?.len();
            raw.validate_with(length, &crate::source::registered_length)
                .map_err(|problem| Error::Unsupported(Unsupported::RawImage(problem)))?;
            let (map, isa) = memory_map::raw_image(raw, source, cancel)?;
            input.memory_map = Some(map);
            input.isa = isa;
            input
        }
    };
    if !program.analysis_exclusions.is_empty() {
        let regions = edited_regions(program, source, cancel)?;
        match input.memory_map.as_mut() {
            Some(map) => map.regions = regions,
            None => input.memory_overrides = Some(regions),
        }
    }
    Ok(input)
}

// Builds engine regions representing `program`'s edited primary-space memory layout.
fn edited_regions(
    program: &kirin_core::program::Program,
    primary: &Path,
    cancel: &Cancellation,
) -> Result<Vec<kirin_engine_protocol::Region>> {
    use kirin_engine_protocol::{Backing, Region};

    let mut out = Vec::new();
    for region in &program.regions {
        let region_end = region.start.saturating_add(region.length);
        let mut cursor = region.start;
        for block in &program.memory {
            let block_end = block.start.saturating_add(block.length);
            let start = cursor.max(block.start);
            let end = region_end.min(block_end);
            if start >= end {
                continue;
            }
            if start > cursor {
                out.push(Region {
                    address: cursor,
                    backing: Backing::Zero {
                        length: start - cursor,
                        volatile: false,
                    },
                    write: region.writable,
                    execute: region.executable,
                });
            }
            let file_end = block
                .start
                .saturating_add(block.bytes.len() as u64)
                .min(end);
            if start < file_end {
                let path = match block.source.as_deref() {
                    None => memory_map::verified(primary, program.source_identity(), cancel)?,
                    Some(identity) => {
                        let path = crate::source::location(identity).ok_or(Error::Refused(
                            kirin_core::note::Refusal::RegionFileUnavailable,
                        ))?;
                        memory_map::verified(&path, identity, cancel)?
                    }
                };
                out.push(Region {
                    address: start,
                    backing: Backing::File {
                        path,
                        offset: block.file_offset + (start - block.start),
                        length: file_end - start,
                    },
                    write: region.writable,
                    execute: region.executable,
                });
            }
            if file_end < end {
                out.push(Region {
                    address: file_end,
                    backing: Backing::Zero {
                        length: end - file_end,
                        volatile: false,
                    },
                    write: region.writable,
                    execute: region.executable,
                });
            }
            cursor = end;
        }
        if cursor < region_end {
            out.push(Region {
                address: cursor,
                backing: Backing::Zero {
                    length: region_end - cursor,
                    volatile: false,
                },
                write: region.writable,
                execute: region.executable,
            });
        }
    }
    Ok(out)
}

/// Returns the engine input that reads the file at `source`, selecting `member` when it is given.
///
/// The engine selects the member of a static library itself.
pub(crate) fn container(source: &Path, member: Option<&str>) -> Input {
    let mut input = Input::file(source);
    input.member = member.map(str::to_owned);
    input
}

/// Returns the engine input for decoding `program`'s code.
///
/// Decoding needs only the bytes at addresses. Loading the whole file, with its symbols,
/// debug info, and runtime metadata, costs seconds per run on a large binary, so a linked
/// program is read through a memory map of its executable memory in the language discovery
/// reported.
///
/// Discovery, strings, and decompiling read the file itself through `for_program`. So do raw
/// images, archive members, relocatable objects, and programs without a reported language.
/// 32-bit ARM also reads the file. Its decoding follows the ARM/Thumb context that load-time
/// discovery sets from the mapping symbols in the file.
pub(crate) fn decode_input(
    source: &Path,
    program: &kirin_core::program::Program,
    cancel: &Cancellation,
) -> Result<Input> {
    let target = match &program.language {
        Some(target)
            if program.raw_image.is_none()
                && program.member.is_none()
                && program.object_sections.is_empty()

                // ARM mapping symbols, which select ARM or Thumb, exist only in the file.
                && !program.arm32() =>
        {
            target
        }
        _ => return for_program(source, program, cancel),
    };
    let regions = executable_regions(program);

    if regions.is_empty() {
        return for_program(source, program, cancel);
    }
    let file = memory_map::verified(source, program.source_identity(), cancel)?;
    let mut input = Input::file(source);
    input.memory_map = Some(memory_map::code(target, &regions, &file));
    Ok(input)
}

// Returns the executable memory of `program` that its own file backs. Each region is placed at its
// address and file offset.
fn executable_regions(program: &kirin_core::program::Program) -> Vec<RawRegion> {
    let mut regions = Vec::new();

    for block in program.memory.iter().filter(|block| block.source.is_none()) {
        let loaded_end = block.start.saturating_add(block.bytes.len() as u64);

        for region in program.regions.iter().filter(|r| r.executable) {
            let start = region.start.max(block.start);
            let end = region.start.saturating_add(region.length).min(loaded_end);
            if start >= end {
                continue;
            }
            regions.push(RawRegion {
                name: region.name.clone(),
                offset: block.file_offset + (start - block.start),
                length: end - start,
                readable: region.readable,
                writable: region.writable,
                executable: true,
                address: start,
                initialized: None,
                source: None,
                volatile: false,
            });
        }
    }

    regions
}
