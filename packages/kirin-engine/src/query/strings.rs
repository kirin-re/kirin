//! Strings in the mapped bytes of a program.
//!
//! The engine lists the strings in the mapped bytes of a program here, the same way `kuna strings
//! --encoding all --no-xrefs` does.

use kirin_core::data::Encoding;
use kirin_engine_protocol::{FoundString, Input};
use kuna_analysis::strings::kuna_stringinv::{self, Inventory, Query, Termination};

// The minimum string length that `kuna strings` uses by default.
const MIN_LENGTH: usize = 5;

/// Lists the strings of `input` in every encoding.
///
/// # Errors
///
/// Returns the message of the loader.
pub fn run(input: &Input) -> Result<Vec<FoundString>, String> {
    let query = Query {
        min_len: MIN_LENGTH,
        ascii: true,
        utf8: true,
        utf16: true,
        section: None,
        termination: Termination::Any,
    };
    let load = crate::input::load(input)?;
    let inventory = if input.memory_map.is_some() {
        // A memory map has no object file, so the scan reads the regions of the loaded map.
        let prog = load.program(kuna_cli::kirin::Purpose::Functions)?;
        let view = prog
            .image_view()
            .ok_or("the memory map loaded without its image")?;
        kuna_stringinv::inventory_in(&view, &query)
    } else {
        of_file(&load.image_bytes()?, load.binary(), &query)?
    };
    Ok(inventory
        .strings
        .into_iter()
        .map(|found| FoundString {
            address: found.addr,
            byte_length: found.byte_len as u64,
            encoding: match found.encoding {
                kuna_stringinv::Encoding::Ascii => Encoding::Ascii,
                kuna_stringinv::Encoding::Utf8 => Encoding::Utf8,
                kuna_stringinv::Encoding::Utf16 => Encoding::Utf16,
            },
            nul_terminated: found.nul_terminated,
            text: found.text,
        })
        .collect())
}

// Scans an object file. A relocatable object is scanned at the addresses where the engine
// lays out its sections.
fn of_file(bytes: &[u8], name: &str, query: &Query) -> Result<Inventory, String> {
    use kuna_analysis::loader::kuna_relocrebase::{rebased_view, select};
    let raw = kuna_analysis::loadimage_object::parse_object(bytes)
        .map_err(|e| format!("could not parse {name}: {e}"))?;
    let view = rebased_view(&raw, bytes);
    let (file, scanned) = select(raw, bytes, &view);
    Ok(
        match view
            .as_ref()
            .filter(|v| v.bytes.as_ptr() == scanned.as_ptr())
        {
            Some(view) => kuna_stringinv::inventory_in_image(&file, query, &view.ranges),
            None => kuna_stringinv::inventory(&file, query),
        },
    )
}
