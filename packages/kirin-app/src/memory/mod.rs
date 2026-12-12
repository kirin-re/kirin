//! Memory map model.
//!
//! These modules model the memory map that the memory window shows.
//!
//! - `layout` contains the memory blocks that the user edits.
//! - `overview` downsamples the layout for painting.
//!
//! [`labels`] builds the captions shown for blocks.

pub mod layout;
pub mod overview;

use std::collections::BTreeMap;

/// Returns display captions for memory blocks given as `(space, name, start)`.
///
/// If a name appears more than once in an address space, its start address is appended to it.
pub fn labels<'a>(blocks: impl IntoIterator<Item = (&'a str, &'a str, u64)>) -> Vec<String> {
    let blocks: Vec<_> = blocks.into_iter().collect();
    let mut counts = BTreeMap::new();

    for &(space, name, _) in &blocks {
        *counts.entry((space, name)).or_insert(0usize) += 1;
    }
    blocks
        .into_iter()
        .map(|(space, name, start)| {
            if counts[&(space, name)] > 1 {
                format!("{name} @ {start:x}")
            } else {
                name.to_owned()
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn repeated_names_get_address_suffixes_only_within_the_same_space() {
        assert_eq!(
            super::labels([
                ("ram", "Segment 1", 0x1000),
                ("ram", ".text", 0x1020),
                ("ram", "Segment 1", 0x1200),
                ("overlay", "Segment 1", 0x1000),
            ]),
            ["Segment 1 @ 1000", ".text", "Segment 1 @ 1200", "Segment 1"]
        );
    }
}
