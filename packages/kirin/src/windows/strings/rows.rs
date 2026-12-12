//! Builds the rows of the Strings table. A row is shown only when it matches every word of the
//! filter, and the rows are sorted. The selection is stored as an address, so sorting and
//! rebuilding do not clear it.

use kirin_app::strings::Row;

use crate::widgets::table::Sort;

/// The table's columns, each as a label and a starting width.
pub const COLUMNS: [(&str, f32); 6] = [
    ("Address", 120.),
    ("Name", 150.),
    ("Region", 90.),
    ("Length", 76.),
    ("Xrefs", 72.),
    ("String", 560.),
];

/// The strings of a program, filtered and sorted into the order the table shows.
#[derive(Default)]
pub struct Rows {
    /// Every string of the program.
    pub rows: Vec<Row>,
    /// The lowercase text of each row, which `filter` matches against.
    search: Vec<String>,
    /// Row indices in the order shown.
    pub visible: Vec<usize>,
    /// The sorted column and its direction. `None` leaves the rows in their own order.
    pub sort: Option<(usize, Sort)>,
    /// The address of the selected string, if any.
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

    /// Shows the rows that contain every word of `query`, ignoring case.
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

    /// Sorts the visible rows by the sort column, with ties kept in index order.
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

    /// Returns the position of the row at `address` among the visible rows, or `None` if hidden.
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

    /// Returns the footer text, a count of the visible strings out of all of them.
    ///
    /// If `closed` is true, the footer text also includes a note that the program view has closed.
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
