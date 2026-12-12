//! Raw byte cells.
//!
//! The listing draws the hex or text column of a row of unclassified bytes as a single text and
//! marks the selection and cursor on top.
//!
//! The listing finds the byte under a press with [`super::raw::address_at`].

use zgui::prelude::*;

use super::state::Listing;

/// Returns the selected columns of the line from `start` to `end`, with the column of the cursor.
///
/// Bit `n` of the mask is set when column `n` is selected. The column of the cursor is `None` when
/// the cursor is not on the line.
fn marks(
    start: u64,
    end: u64,
    selection: &kirin_core::Selection,
    cursor: u64,
) -> (u16, Option<u8>) {
    let first = start & !15;
    let mut mask = 0u16;
    if selection.is_range() {
        for address in start..end {
            if selection.contains(address) {
                mask |= 1 << (address - first);
            }
        }
    }
    let cursor = (start..end)
        .contains(&cursor)
        .then(|| (cursor - first) as u8);
    (mask, cursor)
}

/// Returns the runs of set bits in `mask` as pairs of a first column and a length.
fn runs(mask: u16) -> Vec<(u8, u8)> {
    let mut out = Vec::new();
    let mut column = 0u8;
    while column < 16 {
        if mask >> column & 1 == 1 {
            let first = column;
            while column < 16 && mask >> column & 1 == 1 {
                column += 1;
            }
            out.push((first, column - first));
        } else {
            column += 1;
        }
    }
    out
}

// `view!`'s `if` and `for` need a closure expression, so clippy's `redundant_closure` lint is
// allowed here.
/// Shows the hex column (when `hex` is true) or the text column of the bytes from `start` to `end`.
///
/// The marks for the selection and cursor are drawn on top of `text`.
#[allow(clippy::redundant_closure)]
#[component]
pub fn RawCells(listing: Listing, start: u64, end: u64, hex: bool, text: String) -> impl IntoView {
    let model = listing.model;
    let marks = Memo::new(move |_| {
        let cursor = model.cursor.get();
        model
            .selection
            .with(|selection| marks(start, end, selection, cursor))
    });
    let cell = move || {
        listing
            .columns
            .with(|c| if hex { c.hex_cell() } else { c.text_cell() })
    };
    // A hex mark covers the two digits, not the space after them.
    let width = move |count: u8| {
        let cell = cell();
        if hex {
            cell * f32::from(count) - cell / 3.0
        } else {
            cell * f32::from(count)
        }
    };
    let selected = move || marks.with(|(mask, _)| runs(*mask));
    let class = if hex {
        "kl-cells kl-hex"
    } else {
        "kl-cells kl-ascii"
    };
    view! {
        box(class = class) {
            for run in move || selected(), key = |run: &(u8, u8)| *run {
                box(
                    class = "kl-cell-mark",
                    style:left = move || Some(format!("{}px", cell() * f32::from(run.0))),
                    style:width = move || Some(format!("{}px", width(run.1)))
                )
            }
            if move || marks.with(|(_, cursor)| cursor.is_some()) {
                box(
                    class = "kl-cell-mark kl-cell-cursor",
                    style:left = move || marks.with(|(_, c)| c.map(|c| format!("{}px", cell() * f32::from(c)))),
                    style:width = move || Some(format!("{}px", width(1)))
                )
            }
            text(class = "kl-cells-text") {{text}}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::runs;

    #[test]
    fn marks_join_neighbouring_bytes() {
        assert_eq!(runs(0), vec![]);
        assert_eq!(runs(0b0111_0001), vec![(0, 1), (4, 3)]);
        assert_eq!(runs(u16::MAX), vec![(0, 16)]);
    }
}
