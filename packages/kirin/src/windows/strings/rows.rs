//! Builds the rows of the Strings table. Rows must match every word of the filter, are sorted, and
//! the selected string is kept by its address.

use kirin_app::strings::Row;

use crate::widgets::table::Sort;

/// The columns: label and starting width.
pub const COLUMNS: [(&str, f32); 6] = [
    ("Address", 120.),
    ("Name", 150.),
    ("Region", 90.),
    ("Length", 76.),
    ("Xrefs", 72.),
    ("String", 560.),
];

#[derive(Default)]
pub struct Rows {
    pub rows: Vec<Row>,
    search: Vec<String>,
    /// Row indices in the order shown.
    pub visible: Vec<usize>,
    pub sort: Option<(usize, Sort)>,
    /// The selected string's address, kept through sorting and rebuilds.
    pub selected: Option<u64>,
}

impl Rows {
    pub fn new(rows: Vec<Row>, sort: Option<(usize, Sort)>, selected: Option<u64>) -> Self {
        Self {
            search: rows.iter().map(Row::search_text).collect(),
            rows,
            visible: Vec::new(),
            sort,
            selected,
        }
    }

    /// Shows the rows containing every word of `query`.
    pub fn filter(&mut self, query: &str) {
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        self.visible = self
            .search
            .iter()
            .enumerate()
            .filter_map(|(i, text)| words.iter().all(|word| text.contains(word)).then_some(i))
            .collect();
        self.sort_visible();
    }

    pub fn sort_visible(&mut self) {
        let rows = &self.rows;
        let Some((column, direction)) = self.sort else {
            self.visible.sort_unstable();
            return;
        };
        self.visible.sort_unstable_by(|&a, &b| {
            let (left, right) = (&rows[a], &rows[b]);
            let order = match column {
                0 => left.address.cmp(&right.address),
                1 => left.label.cmp(&right.label),
                2 => left.region.cmp(&right.region),
                3 => left.length.cmp(&right.length),
                4 => left.references.cmp(&right.references),
                _ => left.text.cmp(&right.text),
            };
            let order = if direction == Sort::Descending {
                order.reverse()
            } else {
                order
            };
            order.then(a.cmp(&b))
        });
    }

    /// Returns where the string at `address` shows.
    pub fn position(&self, address: u64) -> Option<usize> {
        self.visible
            .iter()
            .position(|&index| self.rows[index].address == address)
    }

    /// Returns the row shown at `position`.
    pub fn at(&self, position: usize) -> Option<&Row> {
        self.rows.get(*self.visible.get(position)?)
    }

    /// Returns a cell's text. A string that is not ASCII names its encoding.
    pub fn cell(&self, position: usize, column: usize) -> String {
        let Some(row) = self.at(position) else {
            return String::new();
        };
        match column {
            0 => format!("0x{:x}", row.address),
            1 => row.label.clone(),
            2 => row.region.clone(),
            3 => row.length.to_string(),
            4 => row.references.to_string(),
            _ => match row.encoding {
                kirin_core::data::Encoding::Ascii => row.text.clone(),
                _ => format!("{} ({})", row.text, row.encoding_label()),
            },
        }
    }

    /// Returns the footer: how many strings there are, or how many of all show.
    ///
    /// `closed` notes that the view has closed.
    pub fn footer(&self, closed: bool) -> String {
        let total = self.rows.len();
        let mut text = if self.visible.len() == total {
            format!("{total} strings")
        } else {
            format!("{} of {total} strings", self.visible.len())
        };
        if closed {
            text.push_str(". Program view closed");
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kirin_core::data::Encoding;

    fn row(address: u64, text: &str, references: usize) -> Row {
        Row {
            address,
            length: text.len() as u64 + 1,
            encoding: Encoding::Ascii,
            text: text.into(),
            label: format!("s_{address:x}"),
            region: ".rodata".into(),
            references,
        }
    }

    #[test]
    fn filter_matches_every_word_and_sorting_keeps_the_selected_string() {
        let rows = vec![
            row(0x30, "usage: %s", 2),
            row(0x10, "error: %s", 5),
            row(0x20, "no such file", 0),
        ];
        let mut table = Rows::new(rows, Some((4, Sort::Descending)), Some(0x30));
        table.filter("");
        assert_eq!(table.visible, [1, 0, 2]);
        assert_eq!(table.position(0x30), Some(1));
        table.filter("%s ERR");
        assert_eq!(table.visible, [1]);
        table.sort = Some((0, Sort::Ascending));
        table.filter("");
        assert_eq!(table.visible, [1, 2, 0]);
        assert_eq!(table.footer(false), "3 strings");
        table.filter("such");
        assert_eq!(table.footer(true), "1 of 3 strings. Program view closed");
    }
}
