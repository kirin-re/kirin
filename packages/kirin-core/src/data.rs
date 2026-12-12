//! Mapped bytes read as values of a type.
//!
//! [`DataType`] describes how a defined data item is interpreted and shown in the listing.
//! [`DataEvidence`] contains the loader and engine facts that Kirin builds automatic data from.
//! Neither type owns or modifies the underlying bytes.
use crate::types::TypeTable;
use serde::{Deserialize, Serialize};
use std::{fmt, str::FromStr};

//
// MARK: Data model
//

/// Target properties supplied by the loader for reading multi-byte values.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DataLayout {
    /// Size of a pointer in bytes.
    pub pointer_bytes: u8,
    /// If true, multi-byte values are stored with the most significant byte first.
    pub big_endian: bool,
}

impl Default for DataLayout {
    fn default() -> Self {
        Self {
            pointer_bytes: 8,
            big_endian: false,
        }
    }
}

/// Facts about data that the loader collects. Kirin uses them to rebuild automatic data.
///
/// Automatic data is rebuilt as more instruction references are found. The evidence never contains
/// user knowledge.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DataEvidence {
    /// Named objects from the image's symbol tables. They are sorted by address.
    pub symbols: Vec<DataSymbol>,

    /// Addresses of the pointer-sized words that contain an address in the image. These words are
    /// found through the image's relocations.
    ///
    /// The addresses are sorted and unique. Import slots are excluded, because they contain
    /// addresses in other images.
    pub pointers: Vec<u64>,

    /// If true, `pointers` contains every word that stores an address in the image.
    ///
    /// This is true for PIEs, shared objects, PE images with base relocations, and other images
    /// that can be loaded at any address. A fixed-address executable has no relocations for its
    /// pointers, which are plain words.
    #[serde(default)]
    pub relocated: bool,

    /// Strings that the engine found. They are sorted and do not overlap.
    pub strings: Vec<StringEvidence>,

    /// Notes about pointer evidence that could not be read completely.
    #[serde(default)]
    pub notes: Vec<crate::note::Note>,
}

/// Data object that has an entry in a symbol table.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DataSymbol {
    /// Address of the data object.
    pub address: u64,

    /// Size of the object in bytes. It is zero if the symbol table has no size for it.
    pub size: u64,
    /// Name from the symbol table.
    pub name: String,
}

/// String the engine found in mapped bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StringEvidence {
    /// Address of the first byte of the string.
    pub address: u64,

    /// Length of the string in bytes. The length includes the terminator.
    pub length: u64,
    /// Encoding of the string.
    pub encoding: Encoding,
}

/// Fixed-size value type. Integer and float widths are in bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Scalar {
    /// Unsigned integer of the given width in bytes.
    Unsigned(u8),
    /// Signed integer of the given width in bytes.
    Signed(u8),
    /// Floating-point number of the given width in bytes.
    Float(u8),
    /// Pointer with the width given in the [`DataLayout`].
    Pointer,
}

/// Character encoding of a string.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Encoding {
    /// Byte string. Printable ASCII is shown directly, and other bytes are escaped.
    #[default]
    Ascii,
    /// UTF-16 code units in the program's byte order.
    Utf16,

    /// Byte string decoded as UTF-8. Invalid sequences are escaped.
    Utf8,

    /// Four-byte code points in the program's byte order. This is the encoding of `char32_t`, and
    /// of `wchar_t` on Unix.
    Utf32,
}

/// Type of a defined data item.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DataType {
    /// One value of a fixed-size scalar type.
    Scalar(Scalar),
    /// `count` consecutive values of a scalar type.
    Array {
        /// Type of each element.
        element: Scalar,
        /// Number of elements.
        count: u32,
    },

    /// One string that fills the whole range of the item. The terminator, if there is one, is part
    /// of the range.
    String(Encoding),

    /// `count` consecutive items of a user type (`count` is 1 for a single item).
    Typed {
        /// User type of the items.
        id: crate::types::TypeId,
        /// Number of items.
        count: u32,
    },
}

impl Default for DataType {
    // Data items persisted without a `kind` are ASCII strings.
    fn default() -> Self {
        Self::String(Encoding::Ascii)
    }
}

// Maximum number of characters shown in one string row. All of the string's bytes can still be
// selected.
const STRING_PREVIEW_CHARS: usize = 240;

/// Maximum bytes scanned for a terminator when defining a string at a single address.
pub const STRING_SCAN_BYTES: u64 = 64 * 1024;

//
// MARK: Scalars
//
impl Scalar {
    /// Returns the byte width of this scalar under `layout`.
    pub fn size(self, layout: DataLayout) -> u64 {
        match self {
            Self::Unsigned(width) | Self::Signed(width) | Self::Float(width) => width.into(),
            Self::Pointer => layout.pointer_bytes.into(),
        }
    }

    /// Reads the first element of `bytes` as a zero-extended integer.
    ///
    /// Returns `None` if `bytes` is too short.
    pub fn read(self, bytes: &[u8], layout: DataLayout) -> Option<u64> {
        let bytes = bytes.get(..usize::try_from(self.size(layout)).ok()?)?;
        let fold = |value: u64, byte: &u8| (value << 8) | u64::from(*byte);
        Some(if layout.big_endian {
            bytes.iter().fold(0, fold)
        } else {
            bytes.iter().rev().fold(0, fold)
        })
    }

    /// Formats the first value of `bytes` as text without its type prefix.
    ///
    /// Returns `?` if `bytes` is too short for the scalar.
    pub fn value_text(self, bytes: &[u8], layout: DataLayout) -> String {
        let Some(value) = self.read(bytes, layout) else {
            return "?".into();
        };

        match self {
            Self::Unsigned(_) | Self::Pointer => format!("0x{value:x}"),
            Self::Signed(width) => {
                let shift = 64 - 8 * u32::from(width);
                (((value << shift) as i64) >> shift).to_string()
            }
            Self::Float(4) => format!("{:?}", f32::from_bits(value as u32)),
            Self::Float(_) => format!("{:?}", f64::from_bits(value)),
        }
    }

    /// Reads `bytes` as consecutive values and returns the width of the widest one.
    ///
    /// Pass the result to [`Scalar::column_text`] so that the values of one array line
    /// up in columns no wider than they need.
    pub fn column_width(self, bytes: &[u8], layout: DataLayout) -> usize {
        bytes
            .chunks_exact(self.size(layout) as usize)
            .map(|value| self.value_text(value, layout).len())
            .max()
            .unwrap_or(0)
    }

    /// Formats the first value of `bytes`, padded to `width`.
    ///
    /// Hexadecimal values are zero-padded after `0x` so that they fill whole bytes, and decimal
    /// values are left-padded with spaces. Padding all elements of an array to one width aligns
    /// them in columns.
    pub fn column_text(self, bytes: &[u8], layout: DataLayout, width: usize) -> String {
        let text = self.value_text(bytes, layout);
        match (self, text.strip_prefix("0x")) {
            (Self::Unsigned(_) | Self::Pointer, Some(digits)) => {
                format!(
                    "0x{digits:0>0$}",
                    width.saturating_sub(2).next_multiple_of(2)
                )
            }
            _ => format!("{text:>width$}"),
        }
    }

    /// Returns the number of array elements displayed per listing row.
    pub fn per_row(self, layout: DataLayout) -> u64 {
        match self {
            Self::Pointer => 1,
            _ => (16 / self.size(layout)).max(1),
        }
    }
}

//
// MARK: Data types
//

impl DataType {
    /// Returns the size in bytes of the whole item. For an array, this is the size of all of its
    /// elements.
    ///
    /// # Returns
    ///
    /// Returns `None` for strings (which span their whole range) and for user types that have no
    /// size.
    pub fn unit(self, layout: DataLayout, types: &TypeTable) -> Option<u64> {
        match self {
            Self::Scalar(scalar) => Some(scalar.size(layout)),
            Self::Array { element, count } => element.size(layout).checked_mul(count.into()),
            Self::String(_) => None,
            Self::Typed { id, count } => types
                .def_size(id, layout)
                .ok()?
                .checked_mul(count.into())
                .filter(|size| *size > 0),
        }
    }

    /// Formats a whole item for listing display.
    ///
    /// Arrays and composites are summarized by type. The listing renders their
    /// elements and fields per row.
    pub fn display(self, bytes: &[u8], layout: DataLayout, types: &TypeTable) -> String {
        match self {
            Self::Scalar(scalar) => format!("{scalar} {}", scalar.value_text(bytes, layout)),
            Self::Array { .. } => self.to_string(),
            Self::String(encoding) => encoding.display(bytes, layout),
            Self::Typed { .. } => self.spelled(types),
        }
    }

    /// Formats the type in a form such as `struct Entry`, `struct Entry[12]`, or `u32[4]`.
    pub fn spelled(self, types: &TypeTable) -> String {
        match self {
            Self::Typed { id, count: 1 } => types.reference(id),
            Self::Typed { id, count } => format!("{}[{count}]", types.reference(id)),
            other => other.to_string(),
        }
    }

    /// Returns the default label for data of this type at `address`.
    ///
    /// The label has the form `str_<hex>` or `dat_<hex>`. The engine uses the same form for unnamed
    /// globals.
    pub fn label(self, address: u64) -> String {
        match self {
            Self::String(_) => format!("str_{address:x}"),
            _ => format!("dat_{address:x}"),
        }
    }

    /// Returns a plain-language description such as `unsigned 32-bit integer`.
    pub fn description(self, types: &TypeTable) -> String {
        match self {
            Self::Typed { .. } => self.spelled(types),
            Self::Scalar(Scalar::Pointer) => "pointer".into(),
            Self::Scalar(Scalar::Float(4)) => "float".into(),
            Self::Scalar(Scalar::Float(_)) => "double".into(),
            Self::Scalar(Scalar::Unsigned(width)) => format!("unsigned {}-bit integer", width * 8),
            Self::Scalar(Scalar::Signed(width)) => format!("signed {}-bit integer", width * 8),
            Self::Array { element, count } => format!("array of {count} × {element}"),
            Self::String(Encoding::Ascii) => "string".into(),
            Self::String(Encoding::Utf16) => "UTF-16 string".into(),
            Self::String(Encoding::Utf8) => "UTF-8 string".into(),
            Self::String(Encoding::Utf32) => "UTF-32 string".into(),
        }
    }
}

//
// MARK: Encodings
//
impl Encoding {
    /// Returns the size of one code unit in bytes.
    pub fn unit(self) -> u64 {
        match self {
            Self::Ascii | Self::Utf8 => 1,
            Self::Utf16 => 2,
            Self::Utf32 => 4,
        }
    }

    /// Returns the length in bytes up to and including the first code unit that is zero.
    ///
    /// Returns `None` if there is no such code unit.
    pub fn terminated_len(self, bytes: &[u8]) -> Option<u64> {
        let unit = self.unit() as usize;
        bytes
            .chunks_exact(unit)
            .position(|unit| unit.iter().all(|byte| *byte == 0))
            .map(|index| ((index + 1) * unit) as u64)
    }

    /// Returns the text of the string in `bytes` up to its terminator. Characters that need
    /// escaping are written as C escapes.
    ///
    /// Unlike the displayed literal, the text has no quotes and is never shortened.
    pub fn text(self, bytes: &[u8], layout: DataLayout) -> String {
        self.escaped(bytes, layout, usize::MAX).0
    }

    // Returns the string as a quoted C literal of at most `STRING_PREVIEW_CHARS` characters.
    fn display(self, bytes: &[u8], layout: DataLayout) -> String {
        let prefix = match self {
            Self::Ascii => "\"",
            Self::Utf16 => "u\"",
            Self::Utf8 => "u8\"",
            Self::Utf32 => "U\"",
        };
        let (text, complete) = self.escaped(bytes, layout, STRING_PREVIEW_CHARS);
        format!("{prefix}{text}{}", if complete { "\"" } else { "…\"" })
    }

    // Returns the first `limit` characters of the string with C escapes, and whether that is
    // all of it.
    fn escaped(self, bytes: &[u8], layout: DataLayout, limit: usize) -> (String, bool) {
        let mut text = String::new();
        let content = match self.terminated_len(bytes) {
            Some(length) => &bytes[..length as usize - self.unit() as usize],
            None => bytes,
        };
        let mut shown = 0;
        let mut push = |text: &mut String, ch: Option<char>, raw: u32| {
            match ch {
                Some('"') => text.push_str("\\\""),
                Some('\\') => text.push_str("\\\\"),
                Some('\n') => text.push_str("\\n"),
                Some('\r') => text.push_str("\\r"),
                Some('\t') => text.push_str("\\t"),
                Some(ch) if !ch.is_control() => text.push(ch),
                _ if raw <= 0xff => text.push_str(&format!("\\x{raw:02x}")),
                _ => text.push_str(&format!("\\u{raw:04x}")),
            }
            shown += 1;
            shown < limit
        };
        let mut complete = true;

        match self {
            Self::Ascii => {
                for byte in content {
                    let ch = byte.is_ascii().then_some(*byte as char);
                    if !push(&mut text, ch, (*byte).into()) {
                        complete = false;
                        break;
                    }
                }
            }
            Self::Utf8 => {
                for chunk in content.utf8_chunks() {
                    for ch in chunk.valid().chars() {
                        if !push(&mut text, Some(ch), ch as u32) {
                            complete = false;
                            break;
                        }
                    }
                    if !complete {
                        break;
                    }
                    for byte in chunk.invalid() {
                        if !push(&mut text, None, (*byte).into()) {
                            complete = false;
                            break;
                        }
                    }
                    if !complete {
                        break;
                    }
                }
            }
            Self::Utf16 => {
                let units = content.as_chunks::<2>().0.iter().map(|pair| {
                    if layout.big_endian {
                        u16::from_be_bytes(*pair)
                    } else {
                        u16::from_le_bytes(*pair)
                    }
                });

                for decoded in char::decode_utf16(units) {
                    let (ch, raw) = match decoded {
                        Ok(ch) => (Some(ch), ch as u32),
                        Err(error) => (None, error.unpaired_surrogate().into()),
                    };
                    if !push(&mut text, ch, raw) {
                        complete = false;
                        break;
                    }
                }
            }
            Self::Utf32 => {
                for unit in content.as_chunks::<4>().0 {
                    let raw = if layout.big_endian {
                        u32::from_be_bytes(*unit)
                    } else {
                        u32::from_le_bytes(*unit)
                    };
                    if !push(&mut text, char::from_u32(raw), raw) {
                        complete = false;
                        break;
                    }
                }
            }
        }
        (text, complete)
    }
}

//
// MARK: Display and parsing
//
impl fmt::Display for Scalar {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsigned(width) => write!(f, "u{}", u32::from(*width) * 8),
            Self::Signed(width) => write!(f, "i{}", u32::from(*width) * 8),
            Self::Float(width) => write!(f, "f{}", u32::from(*width) * 8),
            Self::Pointer => f.write_str("ptr"),
        }
    }
}

/// Reason that text is not the spelling of a data type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TypeSpellingError {
    /// `name` is neither a built-in type nor a user type.
    ///
    /// If `user_types` is true, the table of user types is not empty, so the user can also choose
    /// one of those.
    Unknown { name: String, user_types: bool },
    /// An array length is missing, zero, or not a number.
    ArrayLength,
    /// A `type#` spelling has a malformed identity or brackets.
    InvalidIdentity,
}

impl FromStr for Scalar {
    type Err = TypeSpellingError;
    fn from_str(text: &str) -> Result<Self, TypeSpellingError> {
        Ok(match text {
            "u8" | "byte" => Self::Unsigned(1),
            "u16" | "word" => Self::Unsigned(2),
            "u32" | "dword" => Self::Unsigned(4),
            "u64" | "qword" => Self::Unsigned(8),
            "i8" => Self::Signed(1),
            "i16" => Self::Signed(2),
            "i32" => Self::Signed(4),
            "i64" => Self::Signed(8),
            "f32" | "float" => Self::Float(4),
            "f64" | "double" => Self::Float(8),
            "ptr" | "pointer" => Self::Pointer,
            _ => {
                return Err(TypeSpellingError::Unknown {
                    name: text.to_owned(),
                    user_types: false,
                });
            }
        })
    }
}

// Stable spelling that is used for persistence and typed entry. Examples are `u32`, `ptr[8]`, and
// `utf16`.
impl fmt::Display for DataType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Scalar(scalar) => scalar.fmt(f),
            Self::Array { element, count } => write!(f, "{element}[{count}]"),
            Self::String(Encoding::Ascii) => f.write_str("string"),
            Self::String(Encoding::Utf16) => f.write_str("utf16"),
            Self::String(Encoding::Utf8) => f.write_str("utf8"),
            Self::String(Encoding::Utf32) => f.write_str("utf32"),
            Self::Typed { id, count: 1 } => write!(f, "type#{}", id.0),
            Self::Typed { id, count } => write!(f, "type#{}[{count}]", id.0),
        }
    }
}

impl DataType {
    /// Parses a type as people write it, including user types from `types`.
    ///
    /// Accepts a built-in (`u32`, `string`, `u8[16]`) or a user type by name (`Node`, `struct
    /// Node`, `Node[4]`).
    ///
    /// # Errors
    ///
    /// Returns a [`TypeSpellingError`] if the text is not the name of a known type or has a
    /// malformed array length.
    pub fn parse_with(
        text: &str,
        types: &crate::types::TypeTable,
    ) -> Result<Self, TypeSpellingError> {
        let builtin = text.parse::<Self>();

        if builtin.is_ok() {
            return builtin;
        }
        let text = text.trim();

        let (name, count) = match text.split_once('[') {
            Some((name, rest)) => {
                let count = rest
                    .strip_suffix(']')
                    .map(str::trim)
                    .and_then(|count| {
                        count.strip_prefix("0x").map_or_else(
                            || count.parse().ok(),
                            |hex| u32::from_str_radix(hex, 16).ok(),
                        )
                    })
                    .filter(|count| *count > 0)
                    .ok_or(TypeSpellingError::ArrayLength)?;
                (name.trim(), count)
            }
            None => (text, 1),
        };
        let name = ["struct ", "union ", "enum "]
            .iter()
            .find_map(|keyword| name.strip_prefix(keyword))
            .unwrap_or(name)
            .trim();

        match types.by_name(name) {
            Some(id) => Ok(Self::Typed { id, count }),
            None if !types.is_empty()
                && matches!(builtin, Err(TypeSpellingError::Unknown { .. })) =>
            {
                Err(TypeSpellingError::Unknown {
                    name: name.to_owned(),
                    user_types: true,
                })
            }
            None => builtin,
        }
    }
}

impl FromStr for DataType {
    type Err = TypeSpellingError;
    fn from_str(text: &str) -> Result<Self, TypeSpellingError> {
        let text = text.trim().to_ascii_lowercase();

        match text.as_str() {
            "string" | "str" | "cstr" | "ascii" => return Ok(Self::String(Encoding::Ascii)),
            "utf16" | "utf-16" | "wstr" => return Ok(Self::String(Encoding::Utf16)),
            "utf8" | "utf-8" | "u8str" => return Ok(Self::String(Encoding::Utf8)),
            "utf32" | "utf-32" | "u32str" => return Ok(Self::String(Encoding::Utf32)),
            _ => {}
        }

        if let Some(rest) = text.strip_prefix("type#") {
            let (id, count) = match rest.split_once('[') {
                Some((id, count)) => (
                    id,
                    count
                        .strip_suffix(']')
                        .ok_or(TypeSpellingError::InvalidIdentity)?,
                ),
                None => (rest, "1"),
            };
            let id = id.parse().map_err(|_| TypeSpellingError::InvalidIdentity)?;
            let count = count
                .parse()
                .ok()
                .filter(|count| *count > 0)
                .ok_or(TypeSpellingError::ArrayLength)?;
            return Ok(Self::Typed {
                id: crate::types::TypeId(id),
                count,
            });
        }
        let Some((element, rest)) = text.split_once('[') else {
            return text.parse().map(Self::Scalar);
        };
        let element = element.trim().parse()?;
        let count = rest
            .strip_suffix(']')
            .map(str::trim)
            .and_then(|count| {
                count.strip_prefix("0x").map_or_else(
                    || count.parse().ok(),
                    |hex| u32::from_str_radix(hex, 16).ok(),
                )
            })
            .filter(|count| *count > 0)
            .ok_or(TypeSpellingError::ArrayLength)?;

        Ok(Self::Array { element, count })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const LE: DataLayout = DataLayout {
        pointer_bytes: 8,
        big_endian: false,
    };

    const BE32: DataLayout = DataLayout {
        pointer_bytes: 4,
        big_endian: true,
    };

    #[test]
    fn column_values_pad_to_the_widest_value_of_their_array() {
        let column = |scalar: Scalar, bytes: &[u8]| {
            let width = scalar.column_width(bytes, LE);
            bytes
                .chunks_exact(scalar.size(LE) as usize)
                .map(|value| scalar.column_text(value, LE, width))
                .collect::<Vec<_>>()
        };
        let unsigned = [9u32, 0x32, 0x100].map(u32::to_le_bytes).concat();
        assert_eq!(
            column(Scalar::Unsigned(4), &unsigned),
            ["0x0009", "0x0032", "0x0100"]
        );
        let signed = [-1i16, 7, 100].map(i16::to_le_bytes).concat();
        assert_eq!(column(Scalar::Signed(2), &signed), [" -1", "  7", "100"]);
    }

    #[test]
    fn type_spelling_round_trips_and_rejects_malformed_input() {
        for text in [
            "u8",
            "u16",
            "u32",
            "u64",
            "i8",
            "i16",
            "i32",
            "i64",
            "f32",
            "f64",
            "ptr",
            "string",
            "utf16",
            "u32[16]",
            "ptr[3]",
            "type#7",
            "type#7[12]",
        ] {
            assert_eq!(text.parse::<DataType>().unwrap().to_string(), text);
        }
        assert_eq!(
            " DWORD[0x10] ".parse::<DataType>().unwrap().to_string(),
            "u32[16]"
        );

        for text in ["", "u24", "u8[0]", "u8[", "u8[x]", "string[4]", "u8[4][2]"] {
            assert!(text.parse::<DataType>().is_err(), "{text}");
        }
    }

    #[test]
    fn scalars_honor_width_sign_endianness_and_pointer_size() {
        let bytes = [0xfe, 0xff, 0xff, 0xff, 0, 0, 0x80, 0x3f];
        assert_eq!(Scalar::Unsigned(2).value_text(&bytes, LE), "0xfffe");
        assert_eq!(Scalar::Signed(4).value_text(&bytes, LE), "-2");
        assert_eq!(Scalar::Signed(1).value_text(&bytes, LE), "-2");
        assert_eq!(Scalar::Unsigned(4).value_text(&bytes, BE32), "0xfeffffff");
        assert_eq!(Scalar::Float(4).value_text(&bytes[4..], LE), "1.0");
        assert_eq!(Scalar::Pointer.read(&bytes, BE32), Some(0xfeff_ffff));
        assert_eq!(Scalar::Pointer.size(LE), 8);
        assert_eq!(Scalar::Unsigned(8).value_text(&bytes[..4], LE), "?");
        assert_eq!(
            DataType::Scalar(Scalar::Signed(4)).display(&bytes, LE, &TypeTable::default()),
            "i32 -2"
        );
        assert_eq!(
            DataType::Array {
                element: Scalar::Unsigned(2),
                count: 4
            }
            .unit(LE, &TypeTable::default()),
            Some(8)
        );
    }

    #[test]
    fn strings_stop_at_the_terminator_escape_and_truncate() {
        let ascii = Encoding::Ascii;
        assert_eq!(ascii.terminated_len(b"hi\0rest"), Some(3));
        assert_eq!(ascii.terminated_len(b"hi"), None);
        assert_eq!(
            DataType::String(ascii).display(b"a\"b\\\n\x01\xff\0junk", LE, &TypeTable::default()),
            "\"a\\\"b\\\\\\n\\x01\\xff\""
        );
        let wide = [b'h', 0, b'i', 0, 0x3d, 0xd8, 0, 0, b'x', 0];
        assert_eq!(Encoding::Utf16.terminated_len(&wide), Some(8));
        assert_eq!(
            DataType::String(Encoding::Utf16).display(&wide, LE, &TypeTable::default()),
            "u\"hi\\ud83d\""
        );
        let utf8 = "▐▀\n\u{1}\0".as_bytes();
        assert_eq!(
            DataType::String(Encoding::Utf8).display(utf8, LE, &TypeTable::default()),
            "u8\"▐▀\\n\\x01\""
        );
        assert_eq!(
            DataType::String(Encoding::Utf8).display(b"a\xffb\0", LE, &TypeTable::default()),
            "u8\"a\\xffb\""
        );
        assert_eq!(
            "utf8".parse::<DataType>(),
            Ok(DataType::String(Encoding::Utf8))
        );
        assert_eq!(DataType::String(Encoding::Utf8).to_string(), "utf8");
        let wide: Vec<u8> = ['h', '▐', '\u{1}', '\0']
            .iter()
            .flat_map(|c| (*c as u32).to_be_bytes())
            .collect();
        let big = DataLayout {
            big_endian: true,
            ..LE
        };
        assert_eq!(Encoding::Utf32.terminated_len(&wide), Some(16));
        assert_eq!(
            DataType::String(Encoding::Utf32).display(&wide, big, &TypeTable::default()),
            "U\"h▐\\x01\""
        );
        assert_eq!(
            "utf32".parse::<DataType>(),
            Ok(DataType::String(Encoding::Utf32))
        );
        let long = vec![b'a'; 1000];
        let shown = DataType::String(ascii).display(&long, LE, &TypeTable::default());
        assert!(shown.ends_with("…\"") && shown.chars().count() < 260);
    }
}
