//! Hex and ASCII byte columns.
//!
//! Kirin formats bytes as the hex and ASCII columns of listings and raw-memory views.

use kirin_core::program::Program;

/// Hex and ASCII text for a row of up to 16 bytes.
pub struct ByteRow {
    /// Space-separated hex bytes. Unknown bytes are shown as `??`.
    pub hex: String,

    /// Printable ASCII. Nonprinting bytes are shown as `.` and unknown bytes as `?`.
    pub ascii: String,

    /// Number of bytes with unknown contents.
    pub unavailable: usize,
}

/// Formats up to 16 of the `length` bytes at `address` as a row.
///
/// Unknown bytes are shown as `??` in hex and `?` in ASCII. Nonprinting bytes are shown as `.`, so
/// an unknown byte is never confused with zero.
pub fn row(program: &Program, address: u64, length: u64) -> ByteRow {
    let mut result = ByteRow {
        hex: String::new(),
        ascii: String::new(),
        unavailable: 0,
    };

    for offset in 0..length.min(16) {
        if offset > 0 {
            result.hex.push(' ');
        }
        match address
            .checked_add(offset)
            .and_then(|at| program.byte_at(at))
        {
            Some(byte) => {
                use std::fmt::Write;
                write!(result.hex, "{byte:02x}").expect("writing to String");
                result
                    .ascii
                    .push(if byte.is_ascii_graphic() || byte == b' ' {
                        byte as char
                    } else {
                        '.'
                    });
            }
            None => {
                result.hex.push_str("??");
                result.ascii.push('?');
                result.unavailable += 1;
            }
        }
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use kirin_core::program::MemoryBlock;

    #[test]
    fn hex_and_ascii_preserve_spaces_zero_fill_unknowns_and_partial_rows() {
        let mut program = kirin_core::program::sample();
        program.memory = vec![MemoryBlock {
            start: 0x1000,
            length: 5,
            file_offset: 0,
            source: None,
            bytes: vec![b'A', b' ', 0xff].into(),
        }];
        let bytes = row(&program, 0x1000, 5);
        assert_eq!(bytes.hex, "41 20 ff 00 00");
        assert_eq!(bytes.ascii, "A ...");
        assert_eq!(bytes.unavailable, 0);
        let bytes = row(&program, 0x107e, 4);
        assert_eq!(bytes.hex, "?? ?? ?? ??");
        assert_eq!(bytes.ascii, "????");
        assert_eq!(bytes.unavailable, 4);
        assert_eq!(row(&program, u64::MAX, 2).hex, "?? ??");
        assert_eq!(row(&program, 0x1000, 1000).ascii.len(), 16);
    }
}
