//! Chooses and writes the input the engine reads for a program.
//!
//! - Objects are read from their own file.
//! - A raw image is read through a memory-map document (`memory_map`), which the engine
//!   loads with its memory-map loader.
//! - Decoding of a linked program reads a memory map of its executable memory
//!   (`decode_input`), and a short window reads the slice of that map around it.
//!
//! Documents are derived data in the cache folder, named by the hash of their content.

use crate::{Cancellation, Error, Result};
use kirin_core::raw_image::RawRegion;
use std::{
    ffi::OsString,
    io::Write,
    path::{Path, PathBuf},
};

/// File the engine is asked to read for a program, with the flags that go with it.
pub(crate) struct Input {
    pub path: PathBuf,
    pub args: Vec<OsString>,

    /// Code memory map of a linked program, from which a window gets a slice.
    slices: Option<std::sync::Arc<Slices>>,
}

/// Contents of a code memory map, kept so a window can be read from a slice of it.
///
/// The engine reads every region of a map when it loads it. Reading a small window from a
/// slice takes half the time and a third of the memory of reading it from the map of tens
/// of megabytes of code.
struct Slices {
    target: String,
    regions: Vec<RawRegion>,

    /// Absolute path of the program file, already verified.
    file: String,
}

/// Alignment and length in bytes of a slice before `MARGIN` is added.
const SLICE: u64 = 1 << 20;

/// Extra bytes at the end of each slice: the largest window plus the longest instruction.
///
/// With this margin, a window of up to 64 KiB starting anywhere in a slice lies within it,
/// with every byte it decodes.
const MARGIN: u64 = 64 * 1024 + 64;

impl Input {
    /// Returns the command-line arguments that read this input.
    pub fn args(&self) -> impl Iterator<Item = &std::ffi::OsStr> {
        self.args.iter().map(OsString::as_os_str)
    }

    /// Returns the input to decode `range` from.
    ///
    /// For a code memory map, this is the slice of the map that holds `range`. Otherwise it
    /// is this input. A slice holds the same bytes at the same addresses in the same
    /// language, so the engine decodes them the same way.
    pub fn window(&self, range: &std::ops::Range<u64>) -> Result<Input> {
        let whole = || Input {
            path: self.path.clone(),
            args: self.args.clone(),
            slices: None,
        };
        let Some(slices) = &self.slices else {
            return Ok(whole());
        };

        // A decode server loads its input once, so a slice would only load another program.
        if crate::kuna::server::decodes() {
            return Ok(whole());
        }
        let Some(regions) = slice(&slices.regions, range) else {
            return Ok(whole());
        };
        let document = super::memory_map::code(&slices.target, &regions, &slices.file);
        Ok(Input {
            path: stored(&document)?,
            args: self.args.clone(),
            slices: None,
        })
    }
}

// Returns the regions of the slice that holds `range`, or `None` if no slice holds all of it.
//
// A slice starts at the `SLICE` boundary at or below `range.start` and reaches `MARGIN`
// bytes past the next one.
fn slice(regions: &[RawRegion], range: &std::ops::Range<u64>) -> Option<Vec<RawRegion>> {
    let start = range.start - range.start % SLICE;
    let end = start.saturating_add(SLICE + MARGIN);
    if range.end.saturating_sub(range.start) > MARGIN - 64 || range.end > end - 64 {
        return None;
    }
    let regions: Vec<RawRegion> = regions
        .iter()
        .filter_map(|region| {
            let address = region.address;
            let from = address.max(start);
            let to = address.saturating_add(region.length).min(end);
            (from < to).then(|| RawRegion {
                offset: region.offset + (from - address),
                length: to - from,
                address: from,
                ..region.clone()
            })
        })
        .collect();
    (!regions.is_empty()).then_some(regions)
}

//
// MARK: Entry points
//
/// Returns the engine input for `program`, loaded from `source`.
///
/// Objects are read as they are. A raw image is read through its memory map.
pub(crate) fn for_program(
    source: &Path,
    program: &kirin_core::program::Program,
    cancel: &Cancellation,
) -> Result<Input> {
    let Some(raw) = &program.raw_image else {
        return Ok(Input {
            slices: None,
            path: source.into(),
            // The engine selects the member of a static library itself.
            args: program
                .member
                .iter()
                .flat_map(|member| [OsString::from("--member"), OsString::from(&member.selector)])
                .collect(),
        });
    };
    let length = std::fs::metadata(source)?.len();
    raw.validate_with(length, &crate::source::registered_length)
        .map_err(|e| Error::Unsupported(e.into()))?;
    Ok(Input {
        path: stored(&super::memory_map::raw_image(raw, source, cancel)?)?,
        args: vec![],
        slices: None,
    })
}

/// Returns the engine input for decoding the code of `program`.
///
/// Decoding needs only bytes at addresses. Loading the whole file with its symbols, debug
/// info and runtime metadata costs seconds per run on a large binary. A linked program is
/// therefore read through a memory map of its executable memory, in the language that
/// discovery reported for it.
///
/// Discovery, strings and decompiling read the file itself (`for_program`), and so does
/// decoding of a program without a reported language. 32-bit ARM also keeps the file,
/// because its decoding follows the ARM/Thumb context that load-time discovery sets from
/// the mapping symbols in the file.
pub(crate) fn decode_input(
    source: &Path,
    program: &kirin_core::program::Program,
    cancel: &Cancellation,
) -> Result<Input> {
    let target = match &program.language {
        Some(target)
            if program.raw_image.is_none()
                && program.member.is_none()
                && !program.relocatable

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
    let file = super::memory_map::verified(source, program.source_identity(), cancel)?;
    let document = super::memory_map::code(target, &regions, &file);
    Ok(Input {
        path: stored(&document)?,
        args: vec![],
        slices: Some(std::sync::Arc::new(Slices {
            target: target.clone(),
            regions,
            file,
        })),
    })
}

//
// MARK: Documents
//
// Returns the file-backed executable memory of a program read from its own file, as regions
// at their addresses with their file offsets.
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

// Returns the path of `document` in the cache folder, writing it there if it is missing.
//
// The name is the hash of the content, so a document that exists is complete and current.
fn stored(document: &[u8]) -> Result<PathBuf> {
    let hash = <sha2::Sha256 as sha2::Digest>::digest(document);
    let directory = crate::paths::cache().join("engine-inputs-v2");
    let path = directory.join(format!("{hash:x}.map.json"));

    if !path.exists() {
        std::fs::create_dir_all(&directory)?;
        let mut file = tempfile::NamedTempFile::new_in(&directory)?;
        file.write_all(document)?;

        // Identical content under the same name, so a concurrent writer is harmless.
        file.persist(&path).map_err(|e| Error::Io(e.error))?;
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_window_reads_the_slice_of_code_around_it() {
        let code = [RawRegion {
            address: 0x40_0000,
            ..RawRegion::file("text", 0x1000, 0x30_0000, 0)
        }];
        let spans = |regions: Option<Vec<RawRegion>>| -> Option<Vec<(u64, u64, u64)>> {
            regions.map(|regions| {
                regions
                    .iter()
                    .map(|r| (r.address, r.offset, r.length))
                    .collect()
            })
        };

        // The slice starts at the MiB boundary below the window and keeps file offsets.
        assert_eq!(
            spans(slice(&code, &(0x51_0000..0x51_0100))),
            Some(vec![(0x50_0000, 0x10_1000, SLICE + MARGIN)])
        );

        // The last slice ends with the code.
        assert_eq!(
            spans(slice(&code, &(0x6f_ff00..0x70_0000))),
            Some(vec![(0x60_0000, 0x20_1000, SLICE)])
        );

        // A window longer than the margin, or outside the code, has no slice.
        assert_eq!(spans(slice(&code, &(0x51_0000..0x53_0000))), None);
        assert_eq!(spans(slice(&code, &(0x80_0000..0x80_0010))), None);
    }
}
