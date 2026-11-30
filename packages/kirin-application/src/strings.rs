//! The Strings window's rows: every string the program defines, whether
//! the engine reported it, analysis inferred it or the user classified it.
use crate::{knowledge::Knowledge, references::Index};
use kirin_domain::{
    data::{DataType, Encoding},
    program::Program,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub address: u64,
    /// Bytes, terminator included.
    pub length: u64,
    pub encoding: Encoding,
    /// The escaped text without its quotes, truncated like the listing.
    pub text: String,
    /// The user's name, else the analysis label.
    pub label: String,
    /// The memory region holding it (empty when none does).
    pub region: String,
    /// How many places refer to it.
    pub references: usize,
}

impl Row {
    /// What the filter matches: text, name, region and address.
    pub fn search_text(&self) -> String {
        format!(
            "{} {} {} 0x{:x} {:x}",
            self.text, self.label, self.region, self.address, self.address
        )
        .to_lowercase()
    }

    pub fn encoding_label(&self) -> &'static str {
        match self.encoding {
            Encoding::Ascii => "ASCII",
            Encoding::Utf16 => "UTF-16",
            Encoding::Utf8 => "UTF-8",
            Encoding::Utf32 => "UTF-32",
        }
    }
}

/// Strings in address order.
pub fn rows(program: &Program, references: &Index, knowledge: Option<&Knowledge>) -> Vec<Row> {
    program
        .data
        .iter()
        .filter_map(|data| {
            let DataType::String(encoding) = data.kind else {
                return None;
            };
            let region = program
                .regions
                .partition_point(|region| region.start <= data.address)
                .checked_sub(1)
                .map(|index| &program.regions[index])
                .filter(|region| region.contains(data.address))
                .map_or_else(String::new, |region| region.name.clone());
            Some(Row {
                address: data.address,
                length: data.bytes.len() as u64,
                encoding,
                text: unquote(&data.display).to_owned(),
                label: crate::symbols::label(program, knowledge, data.address)
                    .unwrap_or(&data.label)
                    .to_owned(),
                region,
                references: references.incoming(data.address).len(),
            })
        })
        .collect()
}

/// `"text"` or `u"text"` as `text`.
fn unquote(display: &str) -> &str {
    let inner = display
        .strip_prefix("u8\"")
        .or_else(|| display.strip_prefix("u\""))
        .or_else(|| display.strip_prefix("U\""))
        .or_else(|| display.strip_prefix('"'))
        .unwrap_or(display);
    inner.strip_suffix('"').unwrap_or(inner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kirin_domain::{program::DefinedData, types::TypeTable};

    #[test]
    fn strings_are_listed_with_their_text_region_and_references() {
        let mut program = kirin_domain::program::sample();
        let region = program.regions[0].clone();
        let bytes = b"hello \"world\"\n\0".to_vec();
        let kind = DataType::String(Encoding::Ascii);
        let display = kind.display(&bytes, program.layout, &TypeTable::default());
        program.data.push(DefinedData {
            address: region.start,
            bytes,
            label: "s_greeting".into(),
            display,
            kind,
        });
        program.data.sort_by_key(|data| data.address);
        let index = Index::new(&program);
        let rows = rows(&program, &index, None);
        let row = rows.iter().find(|row| row.address == region.start).unwrap();
        assert_eq!(row.text, "hello \\\"world\\\"\\n");
        assert_eq!(row.length, 15);
        assert_eq!(row.region, region.name);
        assert_eq!(row.label, "s_greeting");
        assert_eq!(row.encoding_label(), "ASCII");
        assert!(row.search_text().contains("world"));
        assert!(row.search_text().contains(&format!("{:x}", region.start)));
        assert!(rows.iter().all(|row| {
            program
                .data
                .iter()
                .any(|data| data.address == row.address && matches!(data.kind, DataType::String(_)))
        }));
    }

    #[test]
    fn quotes_are_removed_from_both_encodings() {
        assert_eq!(unquote("\"abc\""), "abc");
        assert_eq!(unquote("u\"abc\""), "abc");
        assert_eq!(unquote("\"a…\""), "a…");
    }
}
