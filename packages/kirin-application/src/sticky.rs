//! The linear listing's sticky section heading (a function's, or an
//! unclassified run's), which behaves like CSS `position: sticky` inside the
//! section's rows.
use kirin_domain::program::{Listing, Program};

/// The section (function, else headed unclassified run) containing
/// `address`: its heading row and end address.
pub fn section(program: &Program, listing: &Listing, address: u64) -> Option<(u64, u64)> {
    match program.function_at(address) {
        Some(function) => Some((listing.row_for_address(function.start)?, function.end)),
        None => listing
            .gap_at(address)
            .map(|(heading, range)| (heading, range.end)),
    }
}

/// The heading row to pin while `top` is the first visible row, and the row
/// where its section ends (the heading is pushed up by that row). Returns
/// `None` when `top` belongs to no section or is above its heading.
pub fn heading(program: &Program, listing: &Listing, top: u64) -> Option<(u64, u64)> {
    let address = listing.row(top)?.address();
    let (heading, section_end) = section(program, listing, address)?;
    if heading > top {
        return None;
    }
    // The first row starting at or after the section's end. A row that
    // straddles the end still belongs to the section.
    let mut end = match listing.row_for_address(section_end) {
        Some(row) if listing.row(row)?.address() >= section_end => row,
        Some(row) => row + 1,
        None => listing.len(),
    };
    // Headings (a run's, or the next function's) sit above their address's
    // first row and already belong to what follows.
    while end > heading + 1 && listing.row(end - 1)?.address() >= section_end {
        end -= 1;
    }
    (top < end).then_some((heading, end.max(heading + 1)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pins_inside_the_function_and_releases_after_it() {
        let program = kirin_domain::program::sample();
        let listing = program.listing().unwrap();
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
        let mut program = kirin_domain::program::sample();
        program.instructions.clear();
        program.data.clear();
        program.functions.clear();
        let mut bytes = vec![0; 0x80];
        bytes.fill(0xaa);
        program.memory = vec![kirin_domain::program::MemoryBlock {
            start: 0x1000,
            length: 0x80,
            file_offset: 0,
            source: None,
            bytes: bytes.into(),
        }];
        let listing = program.listing().unwrap();
        // Row 0 is the region's heading, row 1 the run's, rows 2..=9 its lines.
        assert!(matches!(
            listing.row(1),
            Some(kirin_domain::program::Row::Gap { .. })
        ));
        assert_eq!(heading(&program, &listing, 3), Some((1, 10)));
        assert_eq!(heading(&program, &listing, 9), Some((1, 10)));
    }
}
