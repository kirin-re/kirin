//! Section headings pinned to the top of the linear listing.
//!
//! A heading stays pinned while the rows of its section scroll past, the same way as CSS `position:
//! sticky`.
//!
//! A section is a function, an expanded array or composite item, or a headed unclassified run.

use crate::program_view::linear::Listing;
use kirin_core::program::Program;

/// Returns the heading row and end address of the section that contains `address`.
///
/// The section is the first of these that contains `address`:
///
/// - A function.
/// - An expanded array or composite item.
/// - A headed unclassified run.
///
/// # Returns
///
/// Returns `None` if `address` is not in a section or is in a collapsed item.
pub fn section(program: &Program, listing: &Listing, address: u64) -> Option<(u64, u64)> {
    if let Some(function) = program.function_at(address) {
        return Some((listing.row_for_address(function.start)?, function.end));
    }
    if let Some((range, expanded)) = listing.item_at(address) {
        // A collapsed item is shown as its heading alone, so no rows scroll beneath it.
        return expanded
            .then(|| Some((listing.row_for_address(range.start)?, range.end)))
            .flatten();
    }
    listing
        .gap_at(address)
        .map(|(heading, range)| (heading, range.end))
}

/// Returns the heading row to pin while `top` is the first visible row.
///
/// Also returns the first row after the section. The pinned heading moves up as that row scrolls
/// in.
///
/// # Returns
///
/// Returns `None` if `top` is not in a section or is above the heading of its section.
pub fn heading(program: &Program, listing: &Listing, top: u64) -> Option<(u64, u64)> {
    let address = listing.row(top)?.address();
    let (heading, section_end) = section(program, listing, address)?;

    if heading > top {
        return None;
    }

    // Binary-search for the first row that starts at or after the section end. A row that
    // straddles the end still belongs to the section. The end can fall inside an unmapped gap.
    // That gap has no row of its own, so the search compares row addresses instead of looking
    // the end up. A linear walk from the bottom of a huge listing would be too slow.
    let mut end = listing.len();
    let mut first = heading + 1;

    while first < end {
        let middle = first + (end - first) / 2;
        if listing.row(middle)?.address() < section_end {
            first = middle + 1;
        } else {
            end = middle;
        }
    }

    (top < end).then_some((heading, end.max(heading + 1)))
}

/// Returns the top row to restore from a saved `row`.
///
/// The saved row is returned, except when it is the last row and its sticky heading would cover
/// it. Then the row above is returned so that the last row is visible below its heading.
pub fn restored_top(program: &Program, listing: &Listing, row: u64) -> u64 {
    let covered_last = row.checked_add(1) == Some(listing.len())
        && heading(program, listing, row).is_some_and(|(heading, _)| heading < row);
    row.saturating_sub(u64::from(covered_last))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restoring_a_final_collapsed_row_leaves_it_below_its_heading() {
        use kirin_core::program::{MemoryBlock, Region};
        let mut program = kirin_core::program::sample();
        program.functions.clear();
        program.instructions.clear();
        std::sync::Arc::make_mut(&mut program.data).clear();
        program.regions = vec![Region {
            name: "padding".into(),
            start: 0x200_0000_0000,
            length: 1 << 20,
            readable: true,
            writable: false,
            executable: false,
        }];

        program.memory = vec![MemoryBlock {
            start: program.regions[0].start,
            length: 1 << 20,
            file_offset: 0,
            source: None,
            bytes: Default::default(),
        }];

        let listing = Listing::new(&program).unwrap();
        let last = listing.len() - 1;
        assert!(heading(&program, &listing, last).is_some());
        assert_eq!(restored_top(&program, &listing, last), last - 1);
        assert_eq!(restored_top(&program, &listing, 0), 0);
        assert_eq!(restored_top(&program, &listing, last - 1), last - 1);
    }

    #[test]
    fn section_ending_in_a_hole_does_not_walk_the_rest_of_the_listing() {
        use kirin_core::program::Region;
        let mut program = kirin_core::program::sample();
        program.functions.clear();
        program.instructions.clear();
        std::sync::Arc::make_mut(&mut program.data).clear();
        program.memory.clear();
        let region = |start, length| Region {
            name: "unknown".into(),
            start,
            length,
            readable: true,
            writable: false,
            executable: false,
        };
        program.regions = vec![region(0x1000, 0x80), region(0x2000, 1 << 40)];
        let listing = Listing::new(&program).unwrap();
        assert!(listing.row_for_address(0x1080).is_none());
        let started = std::time::Instant::now();
        assert_eq!(heading(&program, &listing, 3), Some((1, 10)));
        assert!(started.elapsed() < std::time::Duration::from_secs(1));
    }

    #[test]
    fn pins_inside_an_expanded_item_and_releases_after_it() {
        use kirin_core::{
            data::{DataType, Scalar},
            program::DefinedData,
        };
        let mut program = kirin_core::program::sample();
        std::sync::Arc::make_mut(&mut program.data).push(DefinedData {
            address: 0x1048,
            bytes: (0..48).collect(),
            label: "table".into(),
            display: String::new(),
            kind: DataType::Array {
                element: Scalar::Unsigned(1),
                count: 48,
            },
        });
        let mut listing = Listing::new(&program).unwrap();
        let heading_row = listing.row_for_address(0x1048).unwrap();
        let last = listing.row_for_address(0x1048 + 47).unwrap();

        assert_eq!(
            heading(&program, &listing, last),
            Some((heading_row, last + 1))
        );
        assert_ne!(
            heading(&program, &listing, last + 1).map(|(row, _)| row),
            Some(heading_row)
        );

        listing.set_item_expanded(0x1048, false);
        assert_eq!(section(&program, &listing, 0x1050), None);
    }

    #[test]
    fn pins_inside_the_function_and_releases_after_it() {
        let program = kirin_core::program::sample();
        let listing = Listing::new(&program).unwrap();
        let main = program.functions.iter().find(|f| f.name == "main").unwrap();
        let heading_row = listing.row_for_address(main.start).unwrap();
        let end = (heading_row..listing.len())
            .find(|row| listing.row(*row).unwrap().address() >= main.end)
            .unwrap();

        assert_eq!(
            heading(&program, &listing, heading_row),
            Some((heading_row, end))
        );
        assert_eq!(
            heading(&program, &listing, end - 1),
            Some((heading_row, end))
        );

        let after = listing.row(end).unwrap().address();
        assert!(
            program.function_at(after).is_none()
                || heading(&program, &listing, end).unwrap().0 != heading_row
        );
    }

    #[test]
    fn unclassified_runs_pin_their_heading() {
        let mut program = kirin_core::program::sample();
        program.instructions.clear();
        std::sync::Arc::make_mut(&mut program.data).clear();
        program.functions.clear();
        let mut bytes = vec![0; 0x80];
        bytes.fill(0xaa);
        program.memory = vec![kirin_core::program::MemoryBlock {
            start: 0x1000,
            length: 0x80,
            file_offset: 0,
            source: None,
            bytes: bytes.into(),
        }];

        let listing = Listing::new(&program).unwrap();

        // Row 0 is the region heading, row 1 the run heading, and rows 2..=9 the run lines.
        assert!(matches!(
            listing.row(1),
            Some(crate::program_view::linear::Row::Gap { .. })
        ));
        assert_eq!(heading(&program, &listing, 3), Some((1, 10)));
        assert_eq!(heading(&program, &listing, 9), Some((1, 10)));
    }
}
