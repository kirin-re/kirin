//! Builds the rows of the Strings window.
//!
//! The window lists every string the program defines, whether the engine reported it,
//! analysis inferred it, or the user classified it.

use crate::{knowledge::Knowledge, references::Index};
use kirin_core::{
    data::{DataType, Encoding},
    program::Program,
};

/// One string defined in the program, shown as a row of the Strings window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// Address of the first byte of the string.
    pub address: u64,

    /// Length in bytes, including the terminator.
    pub length: u64,

    /// Encoding of the bytes, used to decode `text`.
    pub encoding: Encoding,

    /// Escaped text without its quotes, truncated in the same way as the listing.
    pub text: String,

    /// Name of the string. The user's name comes first, then the loader's, then the data item's.
    pub label: String,

    /// Name of the memory region that holds the string, or empty if no region does.
    pub region: String,

    /// Number of incoming references to the string.
    pub references: usize,
}

impl Row {
    /// Returns the lowercase text that the window filter matches against.
    ///
    /// The text joins the string, its label, its region, and its address in hexadecimal.
    pub fn search_text(&self) -> String {
        format!(
            "{} {} {} 0x{:x} {:x}",
            self.text, self.label, self.region, self.address, self.address
        )
        .to_lowercase()
    }

    /// Returns the display name of the string encoding.
    pub fn encoding_label(&self) -> &'static str {
        match self.encoding {
            Encoding::Ascii => "ASCII",
            Encoding::Utf16 => "UTF-16",
            Encoding::Utf8 => "UTF-8",
            Encoding::Utf32 => "UTF-32",
        }
    }
}

/// Returns a row for every defined string in address order.
///
/// Counts come from `references`. Labels use the user's names in `knowledge` when there are any.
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
                text: encoding.text(&data.bytes, program.layout),
                label: crate::symbols::label(program, knowledge, data.address)
                    .unwrap_or(&data.label)
                    .to_owned(),
                region,
                references: references.incoming(data.address).len(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use kirin_core::{program::DefinedData, types::TypeTable};

    #[test]
    fn strings_are_listed_with_their_text_region_and_references() {
        let mut program = kirin_core::program::sample();
        let region = program.regions[0].clone();
        let bytes = b"hello \"world\"\n\0".to_vec();
        let kind = DataType::String(Encoding::Ascii);
        let display = kind.display(&bytes, program.layout, &TypeTable::default());

        std::sync::Arc::make_mut(&mut program.data).push(DefinedData {
            address: region.start,
            bytes,
            label: "s_greeting".into(),
            display,
            kind,
        });

        std::sync::Arc::make_mut(&mut program.data).sort_by_key(|data| data.address);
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
    fn long_strings_are_listed_and_found_in_full() {
        let mut program = kirin_core::program::sample();
        let region = program.regions[0].clone();
        let text = format!("{}needle", "a".repeat(400));
        let mut bytes = text.clone().into_bytes();
        bytes.push(0);
        let kind = DataType::String(Encoding::Ascii);
        let display = kind.display(&bytes, program.layout, &TypeTable::default());
        assert!(!display.contains("needle"));

        std::sync::Arc::make_mut(&mut program.data).push(DefinedData {
            address: region.start,
            bytes,
            label: String::new(),
            display,
            kind,
        });
        std::sync::Arc::make_mut(&mut program.data).sort_by_key(|data| data.address);
        let index = Index::new(&program);
        let rows = rows(&program, &index, None);
        let row = rows.iter().find(|row| row.address == region.start).unwrap();
        assert_eq!(row.text, text);
        assert!(row.search_text().contains("needle"));
    }
}
