//! Strings table rows.
//!
//! The Strings table shows a row only when it matches every word of the filter. The rows are
//! sorted.
//!
//! The selection is stored as an address, so sorting and rebuilding do not clear it.

use kirin_app::strings::Row;

use crate::widgets::table::{Column, Sort};

/// Returns the columns of the table, each with its label and starting width.
pub fn columns() -> Vec<Column> {
    [
        (tr!("column-address"), 120.),
        (tr!("column-name"), 150.),
        (tr!("column-region"), 90.),
        (tr!("column-length"), 76.),
        (tr!("column-references"), 72.),
        (tr!("column-string"), 560.),
    ]
    .into_iter()
    .map(|(label, width)| Column { label, width })
    .collect()
}

/// Strings of a program, filtered and sorted into the order that the table shows.
#[derive(Default)]
pub struct Rows {
    /// Every string of the program.
    pub rows: Vec<Row>,
    /// Lowercase text of each row. `filter` matches against it.
    search: Vec<String>,
    /// Row indices in the order in which they are shown.
    pub visible: Vec<usize>,
    /// Sorted column and its direction. `None` leaves the rows in their own order.
    pub sort: Option<(usize, Sort)>,
    /// Address of the selected string, or `None` if no string is selected.
    pub selected: Option<u64>,
}

impl Rows {
    /// Creates the table over `rows`. Nothing is visible until `filter` runs.
    pub fn new(rows: Vec<Row>, sort: Option<(usize, Sort)>, selected: Option<u64>) -> Self {
        Self {
            search: rows.iter().map(Row::search_text).collect(),
            rows,
            visible: Vec::new(),
            sort,
            selected,
        }
    }

    /// Shows the rows that contain every word of `query`. Case is ignored.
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

    /// Sorts the visible rows by the sort column. Ties are kept in index order.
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

    /// Returns the position of the row at `address` among the visible rows, or `None` if it is
    /// hidden.
    pub fn position(&self, address: u64) -> Option<usize> {
        self.visible
            .iter()
            .position(|&index| self.rows[index].address == address)
    }

    /// Returns the row shown at `position`.
    pub fn at(&self, position: usize) -> Option<&Row> {
        self.rows.get(*self.visible.get(position)?)
    }

    /// Returns the text of a cell. A string that is not ASCII is followed by its encoding.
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

    /// Returns the footer text, which counts the visible strings out of all strings.
    pub fn footer(&self) -> String {
        let total = self.rows.len();
        if self.visible.len() == total {
            tr!("strings-count", total = total)
        } else {
            tr!(
                "strings-count-filtered",
                count = self.visible.len(),
                total = total
            )
        }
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
        assert_eq!(table.footer(), "3 strings");
        table.filter("such");
        assert_eq!(table.footer(), "1 of 3 strings");
    }
}
