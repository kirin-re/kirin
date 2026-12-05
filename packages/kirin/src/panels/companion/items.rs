//! Flat row positions over the visible Inventory groups.
//!
//! Rows resolve into the shared `Grouped` index on demand, so a frame never copies the entries.

use super::{Category, Grouped, Item};
use std::sync::Arc;

/// Rows of a single group list, built from runs of entries with optional subgroup headers.
pub(super) struct Items {
    grouped: Arc<Grouped>,
    runs: Vec<Run>,
    len: usize,
    end_shift: f32,
}

/// Consecutive rows from one category, starting at list position `start`.
struct Run {
    start: usize,
    category: Category,
    header: Option<Item>,

    /// Distance in pixels that the rows of this run are drawn above their slots.
    shift: f32,
}
impl Items {
    /// Creates an empty row list for `grouped`.
    pub fn new(grouped: Arc<Grouped>) -> Self {
        Self {
            grouped,
            runs: Vec::new(),
            len: 0,
            end_shift: 0.,
        }
    }

    /// Appends a run of `shown` entries from `category`, after `header` if given.
    pub fn push(&mut self, category: Category, header: Option<Item>, shown: usize, shift: f32) {
        self.runs.push(Run {
            start: self.len,
            category,
            header,
            shift,
        });
        self.len += shown + usize::from(self.runs.last().unwrap().header.is_some());
    }

    /// Sets the shift for the position one past the last row.
    pub fn finish(&mut self, shift: f32) {
        self.end_shift = shift;
    }

    /// Returns the number of rows, including headers.
    pub fn len(&self) -> usize {
        self.len
    }

    /// Returns the row at `position`.
    pub fn row(&self, position: usize) -> Item {
        assert!(position < self.len);
        let index = self.runs.partition_point(|run| run.start <= position) - 1;
        let run = &self.runs[index];
        let offset = position - run.start;
        if offset == 0
            && let Some(header) = &run.header
        {
            return header.clone();
        }
        Item::Entry(self.grouped.entries[&run.category][offset - usize::from(run.header.is_some())])
    }

    /// Returns how far in pixels the row at `position` is drawn above its slot.
    pub fn shift(&self, position: usize) -> f32 {
        if position >= self.len {
            return self.end_shift;
        }
        let index = self.runs.partition_point(|run| run.start <= position);
        index
            .checked_sub(1)
            .map_or(0., |index| self.runs[index].shift)
    }

    /// Returns the start and end positions of the run containing `position`.
    ///
    /// The start is the header row of the run. Returns `None` if the run has no header.
    pub fn heading(&self, position: usize) -> Option<(usize, usize)> {
        let index = self
            .runs
            .partition_point(|run| run.start <= position)
            .checked_sub(1)?;
        let run = &self.runs[index];
        run.header.as_ref()?;
        Some((
            run.start,
            self.runs.get(index + 1).map_or(self.len, |next| next.start),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headers_entries_and_animation_offsets_match_expanded_rows() {
        let mut grouped = Grouped::default();
        grouped.entries.insert(Category::Imports, vec![7, 2, 9]);
        grouped.entries.insert(Category::Exports, vec![]);
        grouped.entries.insert(Category::Code, vec![8, 5, 6, 4]);
        let mut items = Items::new(Arc::new(grouped));

        for (category, count, shown, closed, shift) in [
            (Category::Imports, 3, 2, false, 0.),
            (Category::Exports, 0, 0, true, 12.),
            (Category::Code, 4, 4, false, 12.),
        ] {
            items.push(
                category,
                Some(Item::Header {
                    category,
                    title: "group",
                    count,
                    closed,
                }),
                shown,
                shift,
            );
        }
        items.finish(12.);
        assert_eq!(items.len(), 9);

        for (position, expected) in [(1, 7), (2, 2), (5, 8), (6, 5), (7, 6), (8, 4)] {
            assert!(matches!(items.row(position), Item::Entry(index) if index == expected));
        }
        assert!(matches!(
            items.row(3),
            Item::Header {
                count: 0,
                closed: true,
                ..
            }
        ));

        for position in 0..3 {
            assert_eq!(items.heading(position), Some((0, 3)));
        }
        assert_eq!(items.heading(3), Some((3, 4)));

        for position in 4..9 {
            assert_eq!(items.heading(position), Some((4, 9)));
        }
        for position in 0..3 {
            assert_eq!(items.shift(position), 0.);
        }
        for position in 3..=9 {
            assert_eq!(items.shift(position), 12.);
        }
    }

    #[test]
    fn large_groups_share_the_index_and_need_one_run() {
        let mut grouped = Grouped::default();
        grouped
            .entries
            .insert(Category::Code, (0..1_000_000).collect());
        let grouped = Arc::new(grouped);
        let mut items = Items::new(grouped.clone());
        items.push(Category::Code, None, 1_000_000, 0.);
        assert!(Arc::ptr_eq(&grouped, &items.grouped));
        assert_eq!(items.runs.len(), 1);
        assert!(matches!(items.row(999_999), Item::Entry(999_999)));
        assert_eq!(items.heading(999_999), None);
        assert_eq!(items.shift(1_000_000), 0.);
    }
}

#[cfg(test)]
mod navigation_tests {
    use super::*;
    use kirin_app::inventory::Row;
    use std::collections::BTreeSet;

    #[test]
    fn first_navigation_respects_group_visibility_and_function_aliases() {
        let row = |category, address, function| Row {
            category,
            address,
            function,
            label: String::new(),
            detail: String::new(),
            symbol: None,
            aside: None,
            length: 1,
        };
        let rows = vec![
            row(Category::Types, Some(1), false),
            row(Category::Imports, None, false),
            row(Category::Imports, Some(0x1000), false),
            row(Category::Code, Some(0x2000), true),
            row(Category::Code, Some(0x1000), true),
            row(Category::Regions, Some(0), false),
        ];
        let grouped = Grouped::new(&rows);
        let mut collapsed = BTreeSet::new();
        assert_eq!(grouped.first_navigation(&collapsed), Some((0x1000, true)));
        collapsed.insert(Category::Imports);
        assert_eq!(grouped.first_navigation(&collapsed), Some((0x2000, true)));
        collapsed.insert(Category::Symbols);
        assert_eq!(grouped.first_navigation(&collapsed), Some((0, false)));
        collapsed.insert(Category::Regions);
        assert_eq!(grouped.first_navigation(&collapsed), None);
    }
}
