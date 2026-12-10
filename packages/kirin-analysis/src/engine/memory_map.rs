//! Builds the memory maps the engine reads a raw image and the code of a program through.
//!
//! A memory map names the target language and, for 32-bit ARM, the instruction set to decode
//! in. It gives each region its address, permissions and backing: bytes read from a file, or
//! zero-filled memory that may be volatile. The engine reads the region bytes from the files
//! themselves, so each file is verified against its content hash before it is named.
//!
//! A memory map holds no entries. The engine discovers functions only from the functions an
//! input declares, so every other run reads the image without the cost of discovery.

use crate::{Cancellation, Error, Result};
use kirin_core::raw_image::{RawImage, RawRegion};
use kirin_engine_protocol::{Backing, MemoryMap, Region};
use std::path::{Path, PathBuf};

/// Returns the memory map for `raw`, whose imported file is at `primary`, and its ARM/Thumb
/// mode.
///
/// A region that reads fewer bytes than it holds becomes a file-backed region followed by a
/// zero-filled one.
///
/// # Errors
///
/// Returns an error if the target is not in the catalog, or if a file that a region reads is
/// unavailable or no longer has its content hash.
pub(super) fn raw_image(
    raw: &RawImage,
    primary: &Path,
    cancel: &Cancellation,
) -> Result<(MemoryMap, Option<String>)> {
    let (target, isa) = raw
        .target_settings()
        .map_err(|e| Error::Unsupported(e.into()))?;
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
            target: target.to_owned(),
            regions,
        },
        isa.map(str::to_owned),
    ))
}

/// Returns the memory map of code `regions` read from `file`, decoded in `target`.
///
/// `file` is the absolute path that `verified` returned.
pub(super) fn code(target: &str, regions: &[RawRegion], file: &Path) -> MemoryMap {
    MemoryMap {
        target: target.to_owned(),
        regions: regions
            .iter()
            .flat_map(|region| parts(region, Some(file)))
            .collect(),
    }
}

/// Returns the absolute path of `path`, after checking that it still holds `identity`.
///
/// # Errors
///
/// Returns an error if the file no longer has its content hash.
pub(super) fn verified(path: &Path, identity: &str, cancel: &Cancellation) -> Result<PathBuf> {
    crate::source::verified_stamp(path, identity, cancel)?;
    Ok(std::path::absolute(path)?)
}

// Returns the memory-map regions of `region`: its bytes from `file`, then its zero fill.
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
