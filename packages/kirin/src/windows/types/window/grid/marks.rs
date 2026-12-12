//! Layout table selection.
//!
//! The selection of the layout table consists of the rows that are marked in addition to the row of
//! the cursor.

use std::collections::BTreeSet;

use super::{Cursor, Key, Row};

/// Rows marked in the layout table apart from the row of the cursor.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Marks {
    /// Indexes of the marked fields or members.
    pub marked: BTreeSet<usize>,
    /// Row from which Shift extends the range. A Ctrl click sets it too.
    pub anchor: Option<Key>,
}

/// Returns the index of the field or member under `cursor`.
///
/// Returns `None` for a gap, for the blank row, and when there is no cursor.
pub(crate) fn item(cursor: Option<Cursor>) -> Option<usize> {
    match cursor {
        Some(Cursor {
            key: Key::Item(index),
            ..
        }) => Some(index),
        _ => None,
    }
}

impl Marks {
    pub fn clear(&mut self) {
        self.marked.clear();
        self.anchor = None;
    }

    /// Returns the indexes of the selected fields or members.
    ///
    /// These are the marked rows, or the row of the cursor when no row is marked.
    pub fn selection(&self, cursor: Option<Cursor>) -> BTreeSet<usize> {
        if self.marked.is_empty() {
            item(cursor).into_iter().collect()
        } else {
            self.marked.clone()
        }
    }

    /// Returns `true` if the row `key` is drawn as selected.
    ///
    /// A gap or the blank row is selected only as the row of the cursor, and only when no row is
    /// marked.
    pub fn selects(&self, key: Key, cursor: Option<Cursor>) -> bool {
        match key {
            Key::Item(index) => self.selection(cursor).contains(&index),
            _ => self.marked.is_empty() && cursor.is_some_and(|c| c.key == key),
        }
    }

    /// Replaces the marks with the fields or members from the anchor row to the row of the cursor.
    pub fn extend_to(&mut self, cursor: Option<Cursor>, rows: &[Row]) {
        let (Some(anchor), Some(cursor)) = (self.anchor, cursor) else {
            return;
        };
        let at = |key: Key| rows.iter().position(|r| r.key == key);
        let (Some(a), Some(b)) = (at(anchor), at(cursor.key)) else {
            return;
        };
        self.marked = rows[a.min(b)..=a.max(b)]
            .iter()
            .filter_map(|r| match r.key {
                Key::Item(index) => Some(index),
                _ => None,
            })
            .collect();
    }

    /// Updates the marks for a click on row `key` with the cursor at `cursor`.
    ///
    /// Shift extends the marks from the anchor to `key`. Ctrl toggles `key`. A plain click clears
    /// the marks, so that only the row of the cursor is selected.
    pub fn click(
        &mut self,
        key: Key,
        shift: bool,
        toggle: bool,
        cursor: Option<Cursor>,
        rows: &[Row],
    ) {
        if shift {
            if self.anchor.is_none() {
                self.anchor = cursor.map(|c| c.key).or(Some(key));
            }
            let moved = cursor.map(|c| Cursor { key, ..c });
            self.extend_to(moved, rows);
        } else if toggle {
            if self.marked.is_empty() {
                self.marked = item(cursor).into_iter().collect();
            }
            if let Key::Item(index) = key
                && !self.marked.remove(&index)
            {
                self.marked.insert(index);
            }
            self.anchor = Some(key);
        } else {
            self.clear();
        }
    }

    /// Marks every field or member.
    pub fn all(&mut self, rows: &[Row]) {
        self.marked = rows
            .iter()
            .filter_map(|r| match r.key {
                Key::Item(index) => Some(index),
                _ => None,
            })
            .collect();
        self.anchor = None;
    }
}

#[cfg(test)]
mod tests {
    use super::super::Column;
    use super::*;

    fn rows(keys: &[Key]) -> Vec<Row> {
        keys.iter()
            .map(|key| Row {
                key: *key,
                cells: Vec::new(),
            })
            .collect()
    }

    fn at(key: Key) -> Option<Cursor> {
        Some(Cursor {
            key,
            column: Column::Name,
        })
    }

    #[core::prelude::v1::test]
    fn shift_extends_and_control_toggles() {
        let rows = rows(&[
            Key::Item(0),
            Key::Gap(4),
            Key::Item(1),
            Key::Item(2),
            Key::New,
        ]);
        let mut marks = Marks::default();
        marks.click(Key::Item(2), true, false, at(Key::Item(0)), &rows);
        assert_eq!(marks.marked, BTreeSet::from([0, 1, 2]));
        marks.click(Key::Item(1), false, true, at(Key::Item(2)), &rows);
        assert_eq!(marks.marked, BTreeSet::from([0, 2]));
        marks.click(Key::Item(1), false, false, at(Key::Item(2)), &rows);
        assert!(marks.marked.is_empty());
        assert_eq!(marks.selection(at(Key::Item(1))), BTreeSet::from([1]));
        // A gap row is selected only as the row of the cursor itself.
        assert!(marks.selects(Key::Gap(4), at(Key::Gap(4))));
    }
}
