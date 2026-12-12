//! Inventory list positions.
//!
//! Kirin maps the positions in the list of a group to Inventory rows without building every row
//! each frame. In Symbols, the list also contains the subgroup headers.

use std::sync::Arc;

use kirin_app::inventory::Category;

use super::grouped::Grouped;

/// Row of the list of a group.
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    /// Index of an Inventory row.
    Entry(usize),
    /// Header of a subgroup in the list of Symbols.
    Header {
        category: Category,
        title: &'static str,
        count: usize,
        closed: bool,
    },
}

/// Rows of the list of one group. They are looked up in `grouped` as they are needed.
pub struct Items {
    grouped: Arc<Grouped>,
    runs: Vec<Run>,
    len: usize,
    end_shift: f32,
}
impl PartialEq for Items {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.grouped, &other.grouped)
            && self.runs == other.runs
            && self.len == other.len
            && self.end_shift == other.end_shift
    }
}
/// Run of list rows from one category. It starts with its header if it has one.
#[derive(PartialEq)]
struct Run {
    start: usize,
    category: Category,
    header: Option<Item>,
    shift: f32,
}
impl Items {
    pub fn new(grouped: Arc<Grouped>) -> Self {
        Self {
            grouped,
            runs: Vec::new(),
            len: 0,
            end_shift: 0.,
        }
    }
    /// Appends `shown` rows of `category` after `header` if there is one.
    ///
    /// `shift` is the vertical offset of these rows.
    pub fn push(&mut self, category: Category, header: Option<Item>, shown: usize, shift: f32) {
        self.runs.push(Run {
            start: self.len,
            category,
            header,
            shift,
        });
        self.len += shown + usize::from(self.runs.last().unwrap().header.is_some());
    }
    /// Sets the vertical offset of the end of the list.
    pub fn finish(&mut self, shift: f32) {
        self.end_shift = shift;
    }
    #[allow(clippy::len_without_is_empty)]
    pub fn len(&self) -> usize {
        self.len
    }
    /// Returns the item at `position`.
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
    /// Returns the vertical offset of the row at `position`.
    pub fn shift(&self, position: usize) -> f32 {
        if position >= self.len {
            return self.end_shift;
        }
        let index = self.runs.partition_point(|run| run.start <= position);
        index
            .checked_sub(1)
            .map_or(0., |index| self.runs[index].shift)
    }
    /// Returns the positions `[start, end)` of the subgroup that contains `position`.
    ///
    /// Returns `None` for a run without a header.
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
