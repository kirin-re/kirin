//! Rows of the references table, filtered and sorted.
//!
//! The selection is the index of a row in `rows`, which does not change when the order does. The
//! selection therefore stays on the same reference when the order changes.

use kirin_app::reference_listing::Row;

use crate::widgets::table::Sort;

/// Rows of a references table with the order in which they are shown.
#[derive(Default)]
pub struct Rows {
    /// Every reference of the address of the table.
    pub rows: Vec<Row>,
    /// Text against which each row is matched when filtering.
    search: Vec<String>,
    /// Row indices in the order in which they are shown.
    pub visible: Vec<usize>,
    /// Column and direction to sort by, or `None` to show the rows in their index order.
    pub sort: Option<(usize, Sort)>,
    /// Row index of the selected reference.
    pub selected: Option<usize>,
}

impl Rows {
    pub fn new(rows: Vec<Row>, sort: Option<(usize, Sort)>) -> Self {
        Self {
            search: rows.iter().map(Row::search_text).collect(),
            rows,
            visible: Vec::new(),
            sort,
            selected: None,
        }
    }

    /// Shows the rows whose text contains `query`.
    pub fn filter(&mut self, query: &str) {
        let query = query.trim().to_lowercase();
        self.visible = self
            .search
            .iter()
            .enumerate()
            .filter_map(|(i, text)| text.contains(&query).then_some(i))
            .collect();
        self.sort_visible();
    }

    pub fn sort_visible(&mut self) {
        let rows = &self.rows;
        let sort = self.sort;
        self.visible.sort_unstable_by(|&a, &b| {
            let Some((column, direction)) = sort else {
                return a.cmp(&b);
            };
            let (left, right) = (&rows[a], &rows[b]);
            let order = match column {
                0 => right.incoming.cmp(&left.incoming),
                1 => left.kind.cmp(&right.kind),
                2 => left.address.cmp(&right.address),
                3 => left.symbol.cmp(&right.symbol),
                _ => left.instruction.cmp(&right.instruction),
            };
            let order = if direction == Sort::Descending {
                order.reverse()
            } else {
                order
            };
            order.then(a.cmp(&b))
        });
    }

    /// Returns the position of the selected reference among the visible rows.
    pub fn selected_position(&self) -> Option<usize> {
        let selected = self.selected?;
        self.visible.iter().position(|&row| row == selected)
    }

    /// Returns the row shown at `position`.
    pub fn at(&self, position: usize) -> Option<&Row> {
        self.rows.get(*self.visible.get(position)?)
    }

    /// Returns the text of the cell at `position` and `column`.
    pub fn cell(&self, position: usize, column: usize) -> String {
        let Some(row) = self.at(position) else {
            return String::new();
        };
        match column {
            0 if row.incoming => tr!("direction-from"),
            0 => tr!("direction-to"),
            1 => row.kind.clone(),
            2 if row.mapped => format!("{:#x}", row.address),
            2 => tr!(
                "references-address-unmapped",
                address = format!("{:#x}", row.address),
            ),
            3 => row.symbol.clone(),
            _ => row.instruction.clone(),
        }
    }

    /// Returns the footer text.
    ///
    /// When every row is visible, the footer counts the incoming and outgoing references.
    /// Otherwise, it counts the matching references.
    pub fn footer(&self) -> String {
        let incoming = self.rows.iter().filter(|row| row.incoming).count();
        let total = self.rows.len();
        if self.visible.len() == total {
            tr!(
                "references-footer",
                incoming = incoming,
                outgoing = total - incoming,
            )
        } else {
            tr!(
                "references-footer-filtered",
                shown = self.visible.len(),
                total = total,
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorting_uses_numeric_addresses_and_preserves_reference_identity_through_filtering() {
        let rows: Vec<Row> = [0x100, 0x20, 0x100]
            .into_iter()
            .enumerate()
            .map(|(index, address)| Row {
                incoming: true,
                address,
                kind: if index == 2 { "Read" } else { "Call" }.into(),
                reference: Default::default(),
                symbol: "target".into(),
                instruction: "call target".into(),
                mnemonic: Some(4),
                mapped: true,
            })
            .collect();
        let mut rows = Rows::new(rows, Some((2, Sort::Ascending)));
        rows.selected = Some(0);
        rows.filter("");
        assert_eq!(rows.visible, [1, 0, 2]);
        assert_eq!(rows.selected_position(), Some(1));
        rows.sort = Some((2, Sort::Descending));
        rows.filter("0x100");
        assert_eq!(rows.visible, [0, 2]);
        rows.filter("");
        assert_eq!(rows.visible, [0, 2, 1]);
        rows.sort = None;
        rows.sort_visible();
        assert_eq!(rows.visible, [0, 1, 2]);
    }

    #[test]
    fn the_footer_counts_directions_or_matches() {
        let row = |incoming| Row {
            incoming,
            address: 1,
            kind: "Call".into(),
            reference: Default::default(),
            symbol: String::new(),
            instruction: String::new(),
            mnemonic: None,
            mapped: true,
        };
        let mut rows = Rows::new(vec![row(true), row(true), row(false)], None);
        rows.filter("");
        assert_eq!(rows.footer(), "2 incoming, 1 outgoing");
        rows.filter("to");
        assert_eq!(rows.footer(), "1 of 3 references");
    }
}
