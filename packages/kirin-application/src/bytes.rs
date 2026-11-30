//! Byte presentation shared by listings and raw-memory views.
use kirin_domain::program::Program;

pub struct ByteRow {
    pub hex: String,
    pub ascii: String,
    pub unavailable: usize,
}

/// Format one bounded row. Unknown contents are distinct from zero and nonprinting bytes.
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
    use kirin_domain::program::MemoryBlock;

    #[test]
    fn boundary_and_page_moves_respect_relative_rows_partial_tails_and_selection() {
        let region = kirin_domain::program::Region {
            name: "unaligned".into(),
            start: 0x1003,
            length: 35,
            readable: true,
            writable: false,
            executable: false,
        };
        let mut selection = ByteSelection::new(0x1018);
        selection.jump(CursorJump::RowStart, 16, 3, false, &region);
        assert_eq!(selection.bounds(), (0x1013, 0x1013));
        selection.jump(CursorJump::RowEnd, 16, 3, true, &region);
        assert_eq!(selection.bounds(), (0x1013, 0x1022));
        selection.jump(CursorJump::RegionEnd, 16, 3, true, &region);
        assert_eq!(selection.bounds(), (0x1013, 0x1025));
        selection.jump(CursorJump::RowEnd, 16, 3, false, &region);
        assert_eq!(selection.bounds(), (0x1025, 0x1025));
        selection.jump(CursorJump::PageUp, 16, 3, false, &region);
        assert_eq!(selection.cursor, 0x1005);
        selection.jump(CursorJump::PageUp, 16, 3, true, &region);
        assert_eq!(selection.bounds(), (0x1003, 0x1005));
        selection.jump(CursorJump::PageDown, u64::MAX, u64::MAX, false, &region);
        assert_eq!(selection.cursor, 0x1025);
        selection.jump(CursorJump::RegionStart, 0, 0, false, &region);
        assert_eq!(selection.bounds(), (0x1003, 0x1003));
    }
    #[test]
    fn utf8_copy_preserves_text_and_controls_without_replacement_characters() {
        let mut program = kirin_domain::program::sample();
        program.memory = vec![MemoryBlock {
            start: 0x1000,
            length: 8,
            file_offset: 0,
            source: None,
            bytes: vec![b'A', 0xc3, 0xa9, b'\n', b'\t', 0, 0xff, b'Z'].into(),
        }];
        let selection = ByteSelection {
            anchor: 0x1000,
            cursor: 0x1005,
        };
        assert_eq!(
            copy(&program, selection, CopyFormat::Utf8).unwrap(),
            "Aé\n\t\0"
        );
        assert!(
            copy(&program, ByteSelection::new(0x1002), CopyFormat::Utf8)
                .unwrap_err()
                .contains("0x1002")
        );
        assert!(
            copy(&program, ByteSelection::new(0x1006), CopyFormat::Utf8)
                .unwrap_err()
                .contains("0x1006")
        );
        assert_eq!(
            copy_hex(&program, ByteSelection::new(0x1006)).unwrap(),
            "ff"
        );
        assert!(copy(&program, ByteSelection::new(0x1070), CopyFormat::Utf8).is_err());
    }
    #[test]
    fn keyboard_ranges_clamp_to_region_and_preserve_the_anchor() {
        let region = kirin_domain::program::Region {
            name: "test".into(),
            start: 0x1000,
            length: 19,
            readable: true,
            writable: false,
            executable: false,
        };
        let mut selection = ByteSelection::new(0x1009);
        selection.move_by(16, true, &region);
        assert_eq!(selection.bounds(), (0x1009, 0x1012));
        selection.move_by(-100, true, &region);
        assert_eq!(selection.bounds(), (0x1000, 0x1009));
        selection.move_by(1, false, &region);
        assert_eq!(selection.bounds(), (0x1001, 0x1001));
        let high = kirin_domain::program::Region {
            start: u64::MAX - 3,
            length: 3,
            ..region
        };
        selection = ByteSelection::new(high.start);
        selection.move_by(16, true, &high);
        assert_eq!(selection.cursor, u64::MAX - 1);
    }
    #[test]
    fn range_copy_is_exact_in_both_directions_and_rejects_unknown_contents() {
        let program = kirin_domain::program::sample();
        let mut selection = ByteSelection::new(0x100d);
        selection.select(0x1009, true);
        assert_eq!(selection.bounds(), (0x1009, 0x100d));
        assert!(selection.contains(0x100b));
        assert!(!selection.contains(0x100e));
        assert_eq!(copy_hex(&program, selection).unwrap(), "e8 32 00 00 00");
        selection.select(0x1012, false);
        assert_eq!(copy_hex(&program, selection).unwrap(), "c3");
        selection.select(0x1013, true);
        assert!(
            copy_hex(&program, selection)
                .unwrap_err()
                .contains("0x1013")
        );
        assert!(
            copy_hex(
                &program,
                ByteSelection {
                    anchor: 0,
                    cursor: u64::MAX
                }
            )
            .is_err()
        );
        assert!(
            copy_hex(
                &program,
                ByteSelection {
                    anchor: 0,
                    cursor: 16 * 1024 * 1024
                }
            )
            .is_err()
        );
    }
    #[test]
    fn hex_and_ascii_preserve_spaces_zero_fill_unknowns_and_partial_rows() {
        let mut program = kirin_domain::program::sample();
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

#[derive(Clone, Copy, Debug)]
pub struct ByteSelection {
    pub anchor: u64,
    pub cursor: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, serde::Deserialize)]
pub enum CursorJump {
    RowStart,
    RowEnd,
    RegionStart,
    RegionEnd,
    PageUp,
    PageDown,
}
impl ByteSelection {
    pub fn new(address: u64) -> Self {
        Self {
            anchor: address,
            cursor: address,
        }
    }
    pub fn select(&mut self, address: u64, extend: bool) {
        if !extend {
            self.anchor = address;
        }
        self.cursor = address;
    }
    pub fn move_by(&mut self, delta: i64, extend: bool, region: &kirin_domain::program::Region) {
        if let Some(end) = region.end().and_then(|end| end.checked_sub(1))
            && region.length > 0
        {
            self.select(
                self.cursor
                    .saturating_add_signed(delta)
                    .clamp(region.start, end),
                extend,
            );
        }
    }
    pub fn jump(
        &mut self,
        jump: CursorJump,
        columns: u64,
        visible_rows: u64,
        extend: bool,
        region: &kirin_domain::program::Region,
    ) {
        let Some(end) = region
            .end()
            .and_then(|end| end.checked_sub(1))
            .filter(|_| region.length > 0)
        else {
            return;
        };
        let columns = columns.max(1);
        let cursor = self.cursor.clamp(region.start, end);
        let row_start = cursor - (cursor - region.start) % columns;
        let page = columns.saturating_mul(visible_rows.saturating_sub(1).max(1));
        let destination = match jump {
            CursorJump::RowStart => row_start,
            CursorJump::RowEnd => row_start.saturating_add(columns - 1).min(end),
            CursorJump::RegionStart => region.start,
            CursorJump::RegionEnd => end,
            CursorJump::PageUp => cursor.saturating_sub(page).max(region.start),
            CursorJump::PageDown => cursor.saturating_add(page).min(end),
        };
        self.select(destination, extend);
    }
    pub fn bounds(self) -> (u64, u64) {
        (self.anchor.min(self.cursor), self.anchor.max(self.cursor))
    }
    pub fn contains(self, address: u64) -> bool {
        let (start, end) = self.bounds();
        start <= address && address <= end
    }
}

#[derive(Clone, Copy)]
pub enum CopyFormat {
    Hex,
    Utf8,
}
impl CopyFormat {
    pub fn label(self) -> &'static str {
        match self {
            Self::Hex => "hex",
            Self::Utf8 => "UTF-8 text",
        }
    }
}

pub fn copy_hex(program: &Program, selection: ByteSelection) -> Result<String, String> {
    copy(program, selection, CopyFormat::Hex)
}

/// Read exact contents first. Display placeholders never become copied byte values.
pub fn copy(
    program: &Program,
    selection: ByteSelection,
    format: CopyFormat,
) -> Result<String, String> {
    let (start, end) = selection.bounds();
    let length = end
        .checked_sub(start)
        .and_then(|length| length.checked_add(1))
        .ok_or("Selection length overflows")?;
    if length > 16 * 1024 * 1024 {
        return Err("Select at most 16 MiB to copy".into());
    }
    let mut bytes = Vec::with_capacity(length as usize);
    for address in start..=end {
        bytes.push(
            program
                .byte_at(address)
                .ok_or_else(|| format!("Bytes unavailable at 0x{address:x}; nothing copied"))?,
        );
    }
    match format {
        CopyFormat::Hex => {
            let mut result = String::with_capacity(bytes.len() * 3 - 1);
            for (index, byte) in bytes.into_iter().enumerate() {
                if index > 0 {
                    result.push(' ');
                }
                use std::fmt::Write;
                write!(result, "{byte:02x}").expect("writing to String");
            }
            Ok(result)
        }
        CopyFormat::Utf8 => String::from_utf8(bytes).map_err(|error| {
            format!(
                "Invalid UTF-8 at 0x{:x}; use Copy hex",
                start + error.utf8_error().valid_up_to() as u64
            )
        }),
    }
}
