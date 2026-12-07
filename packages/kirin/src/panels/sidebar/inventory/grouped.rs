//! Sorts Inventory rows into groups on a worker, once per rebuild.
//!
//! A large program has hundreds of thousands of rows, which is too many to go through every frame.

use std::collections::{BTreeMap, BTreeSet};

use kirin_app::inventory::{Category, Row};

/// The Inventory's top-level groups, in order.
pub const GROUPS: [(Category, &str); 4] = [
    (Category::Symbols, "Symbols"),
    (Category::Annotations, "Annotations"),
    (Category::Types, "Types"),
    (Category::Regions, "Regions"),
];

/// The groups inside Symbols.
pub const SYMBOLS: [(Category, &str); 4] = [
    (Category::Imports, "Imports"),
    (Category::Exports, "Exports"),
    (Category::Code, "Code"),
    (Category::Data, "Data"),
];

/// Returns true if `category` is one of Symbols' subgroups.
pub fn in_symbols(category: Category) -> bool {
    SYMBOLS.iter().any(|(child, _)| *child == category)
}

/// Inventory rows by group, and the number of distinct symbol addresses.
#[derive(Default)]
pub struct Grouped {
    pub entries: BTreeMap<Category, Vec<usize>>,
    /// The distinct addresses among Symbols' subgroups.
    ///
    /// An import's stub or an export is also a function or data, and counts once.
    pub symbols: usize,
    /// First entry of each group, recording its category, row index and address, and whether it
    /// starts a function.
    first: Vec<(Category, usize, u64, bool)>,
}

impl Grouped {
    pub fn new(rows: &[Row]) -> Self {
        let mut entries = BTreeMap::<Category, Vec<usize>>::new();
        for (index, row) in rows.iter().enumerate() {
            if row.address.is_some() {
                entries.entry(row.category).or_default().push(index);
            }
        }
        let symbols = SYMBOLS
            .iter()
            .flat_map(|(category, _)| entries.get(category).into_iter().flatten())
            .filter_map(|&index| rows[index].address)
            .collect::<BTreeSet<_>>()
            .len();
        let mut first: Vec<_> = entries
            .iter()
            .filter(|(category, _)| **category != Category::Types)
            .filter_map(|(&category, indices)| {
                let index = *indices.first()?;
                Some((category, index, rows[index].address?, false))
            })
            .collect();
        let mut functions: BTreeMap<_, _> = first
            .iter()
            .map(|(_, _, address, _)| (*address, false))
            .collect();
        for row in rows.iter().filter(|row| row.function) {
            if let Some(found) = row.address.and_then(|address| functions.get_mut(&address)) {
                *found = true;
            }
        }
        for (_, _, address, function) in &mut first {
            *function = functions[address];
        }
        Self {
            entries,
            symbols,
            first,
        }
    }

    /// Returns the row indices of `category`, in order.
    pub fn entries(&self, category: Category) -> &[usize] {
        self.entries.get(&category).map_or(&[], Vec::as_slice)
    }

    /// Returns the entry that Enter in the filter goes to.
    ///
    /// The result also says whether that entry starts a function.
    pub fn first_navigation(&self, collapsed: &BTreeSet<Category>) -> Option<(u64, bool)> {
        self.first
            .iter()
            .filter(|(category, _, _, _)| {
                !collapsed.contains(category)
                    && !(collapsed.contains(&Category::Symbols) && in_symbols(*category))
            })
            .min_by_key(|(_, index, _, _)| *index)
            .map(|(_, _, address, function)| (*address, *function))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn symbols_count_each_address_once() {
        let row = |category, address| Row {
            category,
            address: Some(address),
            function: false,
            label: String::new(),
            detail: String::new(),
            symbol: None,
            aside: None,
            length: 1,
        };
        let rows = vec![
            row(Category::Imports, 0x10),
            row(Category::Code, 0x10),
            row(Category::Exports, 0x20),
            row(Category::Data, 0x20),
            row(Category::Data, 0x30),
            row(Category::Regions, 0x40),
        ];
        let grouped = Grouped::new(&rows);
        assert_eq!(grouped.symbols, 3);
        assert_eq!(grouped.entries(Category::Data), &[3, 4]);
        assert_eq!(grouped.entries(Category::Types), &[] as &[usize]);
    }
}
