//! Numbers and labels in the Types window.
//!
//! The Types window parses the numbers that the user types here and builds the labels that it shows
//! for types and fields.

use kirin_core::{
    data::DataLayout,
    types::{Field, TypeDef, TypeKind, TypeTable},
};

pub(crate) fn parse_number(text: &str) -> Option<u64> {
    let text = text.trim();
    if let Some(hex) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        u64::from_str_radix(hex, 16).ok()
    } else {
        text.parse().ok()
    }
}
pub(crate) fn parse_signed(text: &str) -> Option<i64> {
    let text = text.trim();
    match text.strip_prefix('-') {
        Some(rest) => parse_number(rest)
            .and_then(|v| i64::try_from(v).ok())
            .map(|v| -v),
        None => parse_number(text).map(|v| v as i64),
    }
}
pub(crate) fn kind_label(def: &TypeDef) -> &'static str {
    match def.kind {
        TypeKind::Struct { .. } => "struct",
        TypeKind::Union { .. } => "union",
        TypeKind::Enum { .. } => "enum",
        TypeKind::Typedef(_) => "typedef",
        TypeKind::Function(_) => "function",
        TypeKind::Opaque { .. } => "opaque",
    }
}
pub(crate) fn count(n: usize, noun: &str) -> String {
    if n == 1 {
        format!("1 {noun}")
    } else {
        format!("{n} {noun}s")
    }
}

/// Returns the indices of the fields that do not fit in `size` bytes in field order.
///
/// A field that only partly fits counts as overflowing. A field whose size the table cannot
/// compute, or whose size is zero, counts as one byte.
pub(crate) fn overflowing(
    table: &TypeTable,
    fields: &[Field],
    size: u64,
    layout: DataLayout,
) -> Vec<usize> {
    fields
        .iter()
        .enumerate()
        .filter(|(_, f)| {
            let length = table.size_of(&f.ty, layout).unwrap_or(1).max(1);
            f.offset.saturating_add(length) > size
        })
        .map(|(i, _)| i)
        .collect()
}

/// Joins `names` with commas. If there are more than five names, lists the first five followed by
/// the number of the rest.
pub(crate) fn preview_list(names: &[&str]) -> String {
    match names.len() {
        0..=5 => names.join(", "),
        n => format!("{} and {} more", names[..5].join(", "), n - 5),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kirin_app::types::c;

    #[core::prelude::v1::test]
    fn fields_reaching_past_the_new_size_are_dropped() {
        let field = |offset, ty: &str| Field {
            offset,
            name: String::new(),
            ty: c::parse_type(ty, &TypeTable::default(), DataLayout::default()).unwrap(),
            comment: String::new(),
            bits: None,
        };
        let fields = [
            field(0, "u64"),
            field(8, "u32"),
            field(0xc, "u32"),
            field(0x10, "u8"),
        ];
        let table = TypeTable::default();
        let layout = DataLayout::default();
        // A field that crosses the new end is removed too.
        assert_eq!(overflowing(&table, &fields, 0xe, layout), [2, 3]);
        assert_eq!(overflowing(&table, &fields, 0x10, layout), [3]);
        assert!(overflowing(&table, &fields, 0x11, layout).is_empty());
    }
}
