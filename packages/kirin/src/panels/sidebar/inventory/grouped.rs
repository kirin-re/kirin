//! Sorting of Inventory rows into groups.
//!
//! Kirin sorts Inventory rows into groups. The Inventory runs this on a worker once per rebuild.
//!
//! A large program has hundreds of thousands of rows, which is too many to go through every frame.

use std::collections::{BTreeMap, BTreeSet};

use kirin_app::inventory::{Category, Row};

/// Top-level groups of the Inventory in the order in which they are shown.
pub const GROUPS: [(Category, &str); 4] = [
    (Category::Symbols, "Symbols"),
    (Category::Annotations, "Annotations"),
    (Category::Types, "Types"),
    (Category::Regions, "Regions"),
];

/// Groups inside Symbols.
pub const SYMBOLS: [(Category, &str); 4] = [
    (Category::Imports, "Imports"),
    (Category::Exports, "Exports"),
    (Category::Code, "Code"),
    (Category::Data, "Data"),
];

/// Inventory rows grouped by category.
#[derive(Default)]
pub struct Grouped {
    /// Indices into the rows of each category. Rows without an address are left out.
    pub entries: BTreeMap<Category, Vec<usize>>,
    /// Number of distinct addresses in the subgroups of Symbols.
    ///
    /// The stub of an import or an export at the address of a function or data counts once.
    pub symbols: usize,
    /// First entry of each category except Types. Each entry is the row index, the address, and
    /// whether the address starts a function.
    first: Vec<(Category, usize, u64, bool)>,
}

impl Grouped {
    /// Sorts `rows` by category. Rows without an address are not listed.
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

    /// Returns the row indices of `category` in sorted order.
    pub fn entries(&self, category: Category) -> &[usize] {
        self.entries.get(&category).map_or(&[], Vec::as_slice)
    }

    /// Returns the address to which Enter in the filter goes and whether it starts a function.
    ///
    /// Entries of collapsed groups are skipped. While Symbols is collapsed, its subgroups are
    /// skipped too.
    pub fn first_navigation(&self, collapsed: &BTreeSet<Category>) -> Option<(u64, bool)> {
        self.first
            .iter()
            .filter(|(category, _, _, _)| {
                !collapsed.contains(category)
                    && !(collapsed.contains(&Category::Symbols)
                        && SYMBOLS.iter().any(|(child, _)| child == category))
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
