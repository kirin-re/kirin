//! Kirin computes the column positions of a listing row at a given zoom.
//!
//! The stylesheet and the hit test for presses both read these values, so the columns that are
//! drawn always match the columns that are clicked.

use super::arrows;
use super::content::BYTE_PREVIEW_WIDTH;
use super::raw::HEX_WIDTH;

/// Text size of the listing in CSS pixels at 100% zoom.
pub const FONT: f32 = 12.25;

/// Column layout of a listing row at one zoom.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Columns {
    pub zoom: f32,
    pub row_height: f32,
    /// If true, the branch-arrow gutter is shown.
    pub gutter: bool,
    /// If true, code and data rows show their byte column.
    pub bytes: bool,
    /// If true, addresses are 16 digits wide.
    pub wide_addresses: bool,
    /// Measured advance of one character in the byte column and the body.
    ///
    /// The value is 0 until the listing has been laid out once.
    pub small_char: f32,
    pub body_char: f32,
}

/// Part of a row on which a press lands.
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum Part {
    Gutter,
    /// Chevron of a row that folds, at the right of the gutter or before the address.
    Fold,
    Address,
    /// Hex cells of a raw row. The field is `x` from their left edge.
    Hex(f32),
    /// Text cells of a raw row. The field is `x` from their left edge.
    Ascii(f32),
    Body,
}

impl Columns {
    pub fn pad(&self) -> f32 {
        12.0 * self.zoom
    }
    pub fn gap(&self) -> f32 {
        6.0 * self.zoom
    }
    pub fn gutter_width(&self) -> f32 {
        arrows::WIDTH * self.zoom
    }
    pub fn address_width(&self) -> f32 {
        (if self.wide_addresses { 128.0 } else { 72.0 }) * self.zoom
    }
    pub fn bytes_width(&self) -> f32 {
        BYTE_PREVIEW_WIDTH * self.zoom
    }
    /// Returns the width of the hex column of a raw row, which is 16 cells of two digits and a
    /// space.
    pub fn raw_width(&self) -> f32 {
        (HEX_WIDTH * self.zoom).max(self.hex_cell() * 16.0)
    }
    /// Returns the width of the hex cell of one byte, which is two digits and a space.
    pub fn hex_cell(&self) -> f32 {
        3.0 * if self.small_char > 0.0 {
            self.small_char
        } else {
            FONT * 0.75 / 0.875 * 0.6 * self.zoom
        }
    }
    /// Returns the width of the character of one byte in the text column.
    pub fn text_cell(&self) -> f32 {
        if self.body_char > 0.0 {
            self.body_char
        } else {
            FONT * 0.6 * self.zoom
        }
    }

    /// Returns the left edge of the address column in content pixels.
    pub fn address_x(&self) -> f32 {
        let leading = if self.gutter {
            self.gutter_width()
        } else {
            self.fold_width()
        };
        self.pad() + leading + self.gap()
    }

    pub fn fold_width(&self) -> f32 {
        16.0 * self.zoom
    }

    /// Returns the left edge of the chevron.
    ///
    /// The chevron is at the right of the gutter when the gutter is shown. Otherwise, the chevron
    /// has a column of its own before the address.
    pub fn fold_x(&self) -> f32 {
        if self.gutter {
            self.pad() + self.gutter_width() - self.gap() - self.fold_width()
        } else {
            self.pad()
        }
    }

    // Returns the gutter or fold part at content `x`, or `None` if `x` is in neither.
    fn leading_part(&self, x: f32) -> Option<Part> {
        let fold_start = if self.gutter {
            self.fold_x()
        } else {
            self.fold_x() - self.gap() / 2.0
        };
        if x >= fold_start && x < self.address_x() - self.gap() / 2.0 {
            Some(Part::Fold)
        } else if self.gutter && x < self.fold_x() {
            Some(Part::Gutter)
        } else {
            None
        }
    }

    /// Returns the left edge of the byte column.
    pub fn bytes_x(&self) -> f32 {
        self.address_x() + self.address_width() + self.gap()
    }

    /// Returns the part of a raw row at content `x`.
    ///
    /// A raw row always shows its byte column.
    pub fn raw_part(&self, x: f32) -> Part {
        if let Some(part) = self.leading_part(x) {
            return part;
        }
        let bytes = self.bytes_x();
        if x < bytes {
            return Part::Address;
        }
        let ascii = bytes + self.raw_width() + self.gap();
        if x < ascii {
            return Part::Hex(x - bytes);
        }
        Part::Ascii(x - ascii)
    }

    /// Returns the part of any other row at content `x`.
    pub fn part(&self, x: f32) -> Part {
        if let Some(part) = self.leading_part(x) {
            part
        } else if x < self.bytes_x() {
            Part::Address
        } else {
            Part::Body
        }
    }

    /// Returns the CSS custom properties that set the sizes at this zoom.
    pub fn variables(&self) -> String {
        let z = self.zoom;
        format!(
            "--kl-row-h: {}px; --kl-pad: {}px; --kl-gap: {}px; --kl-gutter-w: {}px; \
             --kl-fold: {}px; --kl-address: {}px; --kl-bytes: {}px; --kl-raw: {}px; \
             --kl-font: {}px; --kl-small-font: {}px; \
             --kl-facts-font: {}px; --kl-body-gap: {}px; --kl-indent: {}px; \
             --kl-xrefs-pad: {}px {}px; --kl-xrefs-radius: {}px;",
            self.row_height,
            self.pad(),
            self.gap(),
            self.gutter_width(),
            self.fold_width(),
            self.address_width(),
            self.bytes_width(),
            self.raw_width(),
            FONT * z,
            FONT * 0.75 / 0.875 * z,
            FONT * 0.85 * z,
            16.0 * z,
            16.0 * z,
            2.0 * z,
            6.0 * z,
            4.0 * z,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presses_land_in_the_column_drawn_there() {
        let columns = Columns {
            zoom: 1.5,
            row_height: 36.0,
            gutter: true,
            bytes: true,
            wide_addresses: false,
            small_char: 0.0,
            body_char: 0.0,
        };
        assert_eq!(columns.part(columns.pad() + 1.0), Part::Gutter);
        assert_eq!(columns.part(columns.fold_x() + 1.0), Part::Fold);
        assert_eq!(columns.part(columns.address_x() + 1.0), Part::Address);
        assert_eq!(columns.part(columns.bytes_x() + 1.0), Part::Body);
        assert_eq!(columns.raw_part(columns.bytes_x() + 1.0), Part::Hex(1.0));
        let ascii = columns.bytes_x() + columns.raw_width() + columns.gap();
        assert_eq!(columns.raw_part(ascii + 2.0), Part::Ascii(2.0));
    }
}
