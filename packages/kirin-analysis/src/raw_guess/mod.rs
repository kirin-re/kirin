//! Guesses the settings of a raw image import from the file itself.
//!
//! The import wizard offers these as defaults: where the image loads, and which ARM
//! instruction set its code starts in.

mod address;

pub use address::{Evidence, LoadAddressGuess, load_address};

use kirin_core::raw_image::RawImage;
use std::{
    io::{Read, Seek},
    path::Path,
};

/// Returns the instruction set that the first code of the raw image at `path` looks like.
///
/// Reads at most 64 bytes of the file. Without a clear sign in the code, it falls back to
/// the usual instruction set of the processor. Analysis still works out the mode of each
/// function, so this is only where it starts.
pub fn arm_mode(path: &Path, raw: &RawImage) -> &'static str {
    let code = raw
        .regions
        .iter()
        .filter(|region| region.executable && region.source.is_none())
        .filter(|region| region.file_length() > 0)
        .min_by_key(|region| region.address);
    let bytes = code.and_then(|region| {
        let mut file = std::fs::File::open(path).ok()?;
        file.seek(std::io::SeekFrom::Start(region.offset)).ok()?;
        let mut bytes = Vec::with_capacity(64);
        file.take(64.min(region.file_length()))
            .read_to_end(&mut bytes)
            .ok()?;
        Some((bytes, region.address))
    });
    bytes
        .and_then(|(bytes, address)| {
            guess_arm_mode(&bytes, address, raw.target.starts_with("ARM:BE:"))
        })
        .unwrap_or_else(|| default_arm_mode(&raw.target))
}

/// Guesses whether `bytes` at `address` are ARM (`"arm"`) or Thumb (`"thumb"`) code.
///
/// An ARM instruction word holds a condition in its top four bits, which is nearly
/// always "always" (`0xe`). Thumb code read as words seldom has that pattern. A start
/// that is not word aligned can only be Thumb. Reads at most 16 words.
///
/// # Returns
///
/// Returns `None` if the words are not clearly either, or if there are fewer than two.
pub(crate) fn guess_arm_mode(bytes: &[u8], address: u64, big_endian: bool) -> Option<&'static str> {
    if address % 4 == 2 {
        return Some("thumb");
    }
    let words: Vec<_> = bytes.as_chunks::<4>().0.iter().take(16).collect();

    if words.len() < 2 {
        return None;
    }
    let always = words
        .iter()
        .filter(|word| (if big_endian { word[0] } else { word[3] }) >> 4 == 0xe)
        .count();

    if always * 10 >= words.len() * 6 {
        Some("arm")
    } else if always * 10 <= words.len() * 2 {
        Some("thumb")
    } else {
        None
    }
}

// Returns the instruction set an ARM `target` starts in without other evidence.
// Cortex-M profiles and the "Thumb is default" variants start in `"thumb"`. Other
// variants start in `"arm"`.
fn default_arm_mode(target: &str) -> &'static str {
    let variant = target.split(':').nth(3).unwrap_or("");
    if matches!(variant, "Cortex" | "v8-m" | "v8T") {
        "thumb"
    } else {
        "arm"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arm_mode_follows_condition_codes_alignment_and_profile() {
        let words =
            |words: &[u32]| -> Vec<u8> { words.iter().flat_map(|w| w.to_le_bytes()).collect() };
        let arm = words(&[0xe92d_4010, 0xe1a0_4000, 0xe8bd_8010, 0xe12f_ff1e]);
        let thumb = words(&[0x4604_b510, 0xbd10_2000, 0x4770_4608, 0x2101_6800]);
        assert_eq!(guess_arm_mode(&arm, 0x1000, false), Some("arm"));
        assert_eq!(guess_arm_mode(&thumb, 0x1000, false), Some("thumb"));
        assert_eq!(guess_arm_mode(&arm, 0x1002, false), Some("thumb"));
        assert_eq!(guess_arm_mode(&arm[..4], 0x1000, false), None);
        assert_eq!(default_arm_mode("ARM:LE:32:v8-m:default"), "thumb");
        assert_eq!(default_arm_mode("ARM:LE:32:v7:default"), "arm");
    }
}
