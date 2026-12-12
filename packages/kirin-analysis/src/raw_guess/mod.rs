//! Raw import guesses.
//!
//! Kirin guesses the settings of a raw image import from the file itself.
//!
//! The import wizard offers these guesses as defaults. They are the load address of the image and
//! the ARM instruction set of its first code.

mod address;

pub use address::{Evidence, LoadAddressGuess, load_address};

use kirin_core::raw_image::RawImage;
use std::{
    io::{Read, Seek},
    path::Path,
};

/// Guesses whether the raw image at `path` starts in ARM (`"arm"`) or Thumb (`"thumb"`) code.
///
/// The guess reads at most 64 bytes from the lowest-addressed executable region of the imported
/// file. If those bytes show no clear sign, the default of the target is returned. Analysis works
/// out the mode of each function later. This guess sets only the start.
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
/// An ARM instruction word has its condition in the top four bits, and that condition is
/// nearly always "always" (`0xe`). Thumb code read as words seldom has that pattern. An
/// address that is 2 modulo 4 can only be Thumb, because ARM instructions are word aligned.
/// At most 16 words of `bytes` are inspected.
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

// Returns the instruction set that an ARM `target` starts in without other evidence.
// The Cortex-M (`Cortex`), `v8-m`, and `v8T` variants start in `"thumb"`. The others start
// in `"arm"`.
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
