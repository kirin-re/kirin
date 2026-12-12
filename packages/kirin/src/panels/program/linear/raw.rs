//! Unclassified byte rows.
//!
//! The listing lays out unclassified bytes as hex editor cells and finds the byte under a press.

use kirin_core::program::Program;

/// Smallest width of the hex column in CSS pixels at 100 % zoom.
pub const HEX_WIDTH: f32 = 360.0;

/// Cell of one byte in both columns. Partial rows leave the cells of absent bytes blank.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cell {
    /// Column within the 16-byte line.
    pub column: u8,
    pub address: u64,
    pub hex: String,
    pub text: String,
}

/// Returns the hex and character text of the line that contains `start..end`.
///
/// Each byte gets one cell, and a cell is blank where the line has no byte.
///
/// A hex cell is two digits, and a space separates adjacent hex cells. A text cell is one
/// character. Both kinds of cell have a fixed width, so the position of each cell follows from the
/// advance of the font.
pub fn texts(program: &Program, start: u64, end: u64) -> (String, String) {
    let first = start & !15;
    let mut hex = String::with_capacity(48);
    let mut text = String::with_capacity(16);
    let mut cells = cells(program, start, end).into_iter().peekable();
    for column in 0..16u64 {
        if column > 0 {
            hex.push(' ');
        }
        match cells.next_if(|cell| cell.address == first + column) {
            Some(cell) => {
                hex.push_str(&cell.hex);
                text.push_str(&cell.text);
            }
            None => {
                hex.push_str("  ");
                text.push(' ');
            }
        }
    }
    (hex, text)
}

/// Returns the cells of the line that contains `start..end`.
///
/// An address with no byte is shown as `??` in hex and `?` in text. Other bytes that are not
/// printable ASCII are shown as `.`.
pub fn cells(program: &Program, start: u64, end: u64) -> Vec<Cell> {
    let first = start & !15;
    (start..end)
        .map(|address| {
            let byte = program.byte_at(address);
            Cell {
                column: (address - first) as u8,
                address,
                hex: byte.map_or_else(|| "??".to_owned(), |byte| format!("{byte:02x}")),
                text: match byte {
                    Some(byte) if byte.is_ascii_graphic() || byte == b' ' => {
                        (byte as char).to_string()
                    }
                    Some(_) => ".".to_owned(),
                    None => "?".to_owned(),
                },
            }
        })
        .collect()
}

/// Returns the byte of the line that contains `start..end` under `x` pixels from the left edge of a
/// column.
///
/// Each cell is `width` wide. Partial rows have no byte in their blank cells.
pub fn address_at(start: u64, end: u64, x: f32, width: f32) -> Option<u64> {
    if !x.is_finite() || !width.is_finite() || x < 0. || width <= 0. {
        return None;
    }
    // The comparison is against `width * boundary`, the products that painting uses, so that the
    // hit cell matches the drawn one.
    let mut low = 0u64;
    let mut high = 16u64;
    while low < high {
        let middle = (low + high).div_ceil(2);
        if x >= width * middle as f32 {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    let index = low;
    let address = (start & !15).checked_add(index)?;
    (index < 16 && address >= start && address < end).then_some(address)
}

#[cfg(test)]
mod tests {
    use super::address_at;

    #[test]
    fn hit_testing_respects_cell_edges_partial_rows_and_high_addresses() {
        for width in [4.8, 8., 22.5, 67.5] {
            assert_eq!(address_at(0x1003, 0x100d, width * 2., width), None);
            for column in 3..13 {
                assert_eq!(
                    address_at(0x1003, 0x100d, width * (column as f32 + 0.5), width),
                    Some(0x1000 + column)
                );
            }
            assert_eq!(address_at(0x1003, 0x100d, width * 13., width), None);
            assert_eq!(address_at(0x1000, 0x1010, width * 16., width), None);
            assert_eq!(
                address_at(u64::MAX - 15, u64::MAX, width * 14.5, width),
                Some(u64::MAX - 1)
            );
            assert_eq!(
                address_at(u64::MAX - 15, u64::MAX, width * 15., width),
                None
            );
        }
        assert_eq!(address_at(0, 16, -1., 8.), None);
        assert_eq!(address_at(0, 16, f32::NAN, 8.), None);
        assert_eq!(address_at(0, 16, 1., 0.), None);
    }
}
