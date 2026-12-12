//! Choice of what the engine reads for a program in each run.
//!
//! - Most programs are read from their own file.
//! - A raw image is read through its memory map.
//! - Decoding of a linked program reads a memory map of its executable memory (`decode_input`).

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
    let Some(raw) = &program.raw_image else {
        return Ok(container(
            source,
            program
                .member
                .as_ref()
                .map(|member| member.selector.as_str()),
        ));
    };
    let mut input = Input::file(source);
    let length = std::fs::metadata(source)?.len();
    raw.validate_with(length, &crate::source::registered_length)
        .map_err(|problem| Error::Unsupported(Unsupported::RawImage(problem)))?;
    let (map, isa) = memory_map::raw_image(raw, source, cancel)?;
    input.memory_map = Some(map);
    input.isa = isa;
    Ok(input)
}

/// Returns the engine input that reads the file at `source`, selecting `member` when it is given.
///
/// The engine selects the member of a static library itself.
pub(crate) fn container(source: &Path, member: Option<&str>) -> Input {
    let mut input = Input::file(source);
    input.member = member.map(str::to_owned);
    input
}

/// Returns the engine input for decoding the code of `program`.
///
/// Decoding needs only the bytes at addresses. Loading the whole file, with its symbols,
/// debug info, and runtime metadata, costs seconds per run on a large binary. A linked
/// program is therefore read through a memory map of its executable memory, in the language
/// that discovery reported for it.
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
