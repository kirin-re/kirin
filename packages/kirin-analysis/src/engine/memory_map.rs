//! Memory maps for the engine.
//!
//! The engine reads a raw image through a memory map that Kirin builds. It reads the code of a
//! linked program the same way.
//!
//! A memory map contains the target language and, for 32-bit ARM, the instruction set to decode in.
//! Each region has an address, permissions, and a backing. The backing is either bytes read from a
//! file or zero-filled memory that may be volatile. The engine reads the bytes from the files
//! itself, so Kirin verifies each file against its content hash before it adds the file to a map.
//!
//! A memory map has no functions of its own. The engine discovers functions only from the ones that
//! an input declares (`Input::functions`). A run without declared functions therefore reads the
//! image without the cost of discovery.

use crate::{Cancellation, Error, Result};
use kirin_core::raw_image::{RawImage, RawRegion};
use kirin_engine_protocol::{Backing, MemoryMap, Region};
use std::path::{Path, PathBuf};

/// Returns the memory map of the raw image `raw` and its ARM/Thumb mode.
///
/// `primary` is the file that `raw` was imported from. A region with fewer file bytes than its
/// length becomes a file-backed region followed by a zero-filled one.
///
/// # Errors
///
/// Returns an error if the file of a region is unavailable or no longer has its content hash.
pub(super) fn raw_image(
    raw: &RawImage,
    primary: &Path,
    cancel: &Cancellation,
) -> Result<(MemoryMap, Option<String>)> {
    let mut regions = Vec::new();

    for region in &raw.regions {
        let file = match region.file_length() {
            0 => None,
            _ => Some(match region.other_source(raw) {
                None => verified(primary, &raw.source_identity, cancel)?,
                Some(identity) => {
                    let path = crate::source::location(identity).ok_or_else(|| {
                        Error::Engine("A region reads a file that is unavailable".into())
                    })?;
                    verified(&path, identity, cancel)?
                }
            }),
        };
        regions.extend(parts(region, file.as_deref()));
    }
    Ok((
        MemoryMap {
            target: raw.target.clone(),
            regions,
        },
        raw.isa.clone(),
    ))
}

/// Returns the memory map that reads the code `regions` from `file`, decoding them as `target`.
///
/// `file` must be the absolute path that `verified` returned.
pub(super) fn code(target: &str, regions: &[RawRegion], file: &Path) -> MemoryMap {
    MemoryMap {
        target: target.to_owned(),
        regions: regions
            .iter()
            .flat_map(|region| parts(region, Some(file)))
            .collect(),
    }
}

/// Returns the absolute path of `path` after checking that the file still has the content identity
/// `identity`.
///
/// # Errors
///
/// Returns an error if the file no longer has its content hash.
pub(super) fn verified(path: &Path, identity: &str, cancel: &Cancellation) -> Result<PathBuf> {
    crate::source::verified_stamp(path, identity, cancel)?;
    Ok(std::path::absolute(path)?)
}

// Returns the memory-map regions of `region`. The first part reads its bytes from `file`. The
// second part is its zero fill.
fn parts(region: &RawRegion, file: Option<&Path>) -> Vec<Region> {
    let loaded = region.file_length();
    let mut parts = Vec::new();
    let mut push = |address, backing| {
        parts.push(Region {
            address,
            backing,
            write: region.writable,
            execute: region.executable,
        })
    };

    if let Some(file) = file.filter(|_| loaded > 0) {
        push(
            region.address,
            Backing::File {
                path: file.to_owned(),
                offset: region.offset,
                length: loaded,
            },
        );
    }
    if loaded < region.length {
        push(
            region.address + loaded,
            Backing::Zero {
                length: region.length - loaded,
                volatile: region.volatile,
            },
        );
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regions_name_their_files_and_split_off_zero_fill() {
        let dir = tempfile::tempdir().unwrap();
        let primary = dir.path().join("fw.bin");
        let second = dir.path().join("rom.bin");
        std::fs::write(&primary, [0x90u8; 0x40]).unwrap();
        std::fs::write(&second, [0x11u8; 0x10]).unwrap();
        let cancel = Cancellation::default();
        let rom = crate::source::identity(&second, &cancel).unwrap();
        crate::source::register(&rom, &second);
        let mut raw = RawImage::whole_file(
            "ARM:LE:32:Cortex:default",
            &crate::source::identity(&primary, &cancel).unwrap(),
            0x8000,
            0x20,
        );
        raw.isa = Some("thumb".into());
        raw.regions.push(RawRegion {
            writable: true,
            executable: false,
            initialized: Some(0x8),
            ..RawRegion::file("data", 0x20, 0x100, 0x2_0000)
        });
        raw.regions.push(RawRegion {
            executable: false,
            source: Some(rom),
            ..RawRegion::file("rom", 4, 8, 0x9000)
        });
        raw.regions.push(RawRegion {
            writable: true,
            executable: false,
            initialized: Some(0),
            volatile: true,
            ..RawRegion::file("uart", 0, 0x10, 0x4000_0000)
        });

        let (map, isa) = raw_image(&raw, &primary, &cancel).unwrap();
        assert_eq!(isa.as_deref(), Some("thumb"));
        let file = |path: &Path, offset, length| Backing::File {
            path: path.to_owned(),
            offset,
            length,
        };
        let region = |address, backing, write| Region {
            address,
            backing,
            write,
            execute: !write && address == 0x8000,
        };
        assert_eq!(
            map,
            MemoryMap {
                target: "ARM:LE:32:Cortex:default".into(),
                regions: vec![
                    region(0x8000, file(&primary, 0, 0x20), false),
                    region(0x2_0000, file(&primary, 0x20, 8), true),
                    region(
                        0x2_0008,
                        Backing::Zero {
                            length: 0xf8,
                            volatile: false
                        },
                        true
                    ),
                    region(0x9000, file(&second, 4, 8), false),
                    region(
                        0x4000_0000,
                        Backing::Zero {
                            length: 0x10,
                            volatile: true
                        },
                        true
                    ),
                ],
            }
        );
    }

    #[test]
    fn a_changed_file_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fw.bin");
        std::fs::write(&path, [0x90u8; 0x20]).unwrap();
        let cancel = Cancellation::default();
        let raw = RawImage::whole_file(
            "x86:LE:32:default:gcc",
            &crate::source::identity(&path, &cancel).unwrap(),
            0x8000,
            0x20,
        );
        std::fs::write(&path, [0xc3u8; 0x21]).unwrap();
        assert!(raw_image(&raw, &path, &cancel).is_err());
    }
}
