//! Writes memory-map documents, the engine input for a raw image and for decoding code.
//!
//! A document names the target language and, for 32-bit ARM, the instruction set to decode
//! in. It gives each region its address, permissions and backing: bytes read from a file, or
//! zero-filled memory that may be volatile. The engine reads the region bytes from the files
//! themselves, so each file is verified against its content hash before it is named.
//!
//! A document holds no entries. The engine discovers functions only from the functions a
//! command declares, so every other run reads the image without the cost of discovery.

use crate::{Cancellation, Error, Result};
use kirin_core::raw_image::{RawImage, RawRegion};
use serde_json::{Value, json};
use std::path::Path;

/// Returns the memory-map document for `raw`, whose imported file is at `primary`.
///
/// A region that reads fewer bytes than it holds becomes a file-backed region followed by a
/// zero-filled one.
///
/// # Errors
///
/// Returns an error if the target is not in the catalog, or if a file that a region reads is
/// unavailable, no longer has its content hash, or has a path that is not valid UTF-8.
pub(super) fn raw_image(raw: &RawImage, primary: &Path, cancel: &Cancellation) -> Result<Vec<u8>> {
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
    Ok(document(target, isa, regions))
}

/// Returns the memory-map document of code `regions` read from `file`, decoded in `target`.
///
/// `file` is the absolute path that `verified` returned.
pub(super) fn code(target: &str, regions: &[RawRegion], file: &str) -> Vec<u8> {
    let regions = regions
        .iter()
        .flat_map(|region| parts(region, Some(file)))
        .collect();
    document(target, None, regions)
}

/// Returns the absolute path of `path` as text, after checking that it still holds `identity`.
///
/// # Errors
///
/// Returns an error if the file no longer has its content hash or its path is not valid UTF-8.
pub(super) fn verified(path: &Path, identity: &str, cancel: &Cancellation) -> Result<String> {
    crate::source::verified_stamp(path, identity, cancel)?;
    std::path::absolute(path)?
        .into_os_string()
        .into_string()
        .map_err(|_| Error::Unsupported("The file path is not valid UTF-8".into()))
}

// Returns the document regions of `region`: its bytes from `file`, then its zero fill.
fn parts(region: &RawRegion, file: Option<&str>) -> Vec<Value> {
    let with_permissions = |mut value: Value| {
        value["write"] = region.writable.into();
        value["execute"] = region.executable.into();
        value
    };
    let loaded = region.file_length();
    let mut parts = Vec::new();

    if let Some(file) = file.filter(|_| loaded > 0) {
        parts.push(with_permissions(json!({
            "address": region.address,
            "file": file,
            "offset": region.offset,
            "length": loaded,
        })));
    }
    if loaded < region.length {
        parts.push(with_permissions(json!({
            "address": region.address + loaded,
            "zero": region.length - loaded,
            "volatile": region.volatile,
        })));
    }
    parts
}

fn document(target: &str, isa: Option<&str>, regions: Vec<Value>) -> Vec<u8> {
    let mut document = format!(r#"{{"kirin-memory-map":1,"target":{}"#, Value::from(target));
    if let Some(isa) = isa {
        document.push_str(&format!(r#","isa":{}"#, Value::from(isa)));
    }

    // The engine recognizes the document by its leading bytes, so the version comes first.
    document.push_str(&format!(r#","regions":{}}}"#, Value::from(regions)));
    document.into_bytes()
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

        let bytes = raw_image(&raw, &primary, &cancel).unwrap();
        assert!(bytes.starts_with(br#"{"kirin-memory-map":1,"#));
        let (primary, second) = (primary.to_str().unwrap(), second.to_str().unwrap());
        assert_eq!(
            serde_json::from_slice::<Value>(&bytes).unwrap(),
            json!({
                "kirin-memory-map": 1,
                "target": "ARM:LE:32:Cortex:default",
                "isa": "thumb",
                "regions": [
                    {"address": 0x8000, "file": primary, "offset": 0, "length": 0x20, "write": false, "execute": true},
                    {"address": 0x2_0000, "file": primary, "offset": 0x20, "length": 8, "write": true, "execute": false},
                    {"address": 0x2_0008, "zero": 0xf8, "volatile": false, "write": true, "execute": false},
                    {"address": 0x9000, "file": second, "offset": 4, "length": 8, "write": false, "execute": false},
                    {"address": 0x4000_0000, "zero": 0x10, "volatile": true, "write": true, "execute": false},
                ],
            })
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
