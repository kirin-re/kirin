//! Explorer rows are data; rendering can virtualize them without owning analysis objects.
use kirin_domain::program::Program;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Category {
    Functions,
    Data,
    Annotations,
    Regions,
    /// User types; a row's `address` is its type identity, not an address.
    Types,
}

pub fn visible_indices(rows: &[Row], collapsed: &BTreeSet<Category>) -> Vec<usize> {
    rows.iter()
        .enumerate()
        .filter_map(|(index, row)| {
            (row.address.is_none() || !collapsed.contains(&row.category)).then_some(index)
        })
        .collect()
}

#[derive(Clone, Debug)]
pub struct Row {
    pub category: Category,
    pub label: String,
    pub detail: String,
    pub address: Option<u64>,
    pub length: u64,
}

impl Row {
    pub fn contains(&self, address: u64) -> bool {
        self.address
            .is_some_and(|start| address >= start && address - start < self.length)
    }
}

pub fn rows(program: &Program, query: &str) -> Vec<Row> {
    rows_with_knowledge(program, None, query)
}

pub fn rows_with_knowledge(
    program: &Program,
    knowledge: Option<&crate::knowledge::Knowledge>,
    query: &str,
) -> Vec<Row> {
    let query = query.trim().to_lowercase();
    let matches = |name: &str, detail: &str, address: u64| {
        query.is_empty()
            || name.to_lowercase().contains(&query)
            || detail.to_lowercase().contains(&query)
            || format!("0x{address:x}").contains(&query)
    };
    let mut result = Vec::new();
    let mut section = |category: Category, title: &str, entries: Vec<Row>| {
        if !entries.is_empty() {
            result.push(Row {
                category,
                label: format!("{title} ({})", entries.len()),
                detail: String::new(),
                address: None,
                length: 0,
            });
            result.extend(entries);
        }
    };
    section(
        Category::Functions,
        "Functions",
        program
            .functions
            .iter()
            .filter(|f| {
                matches(
                    crate::symbols::user_name(program, knowledge, f.start).unwrap_or(&f.name),
                    &f.name,
                    f.start,
                )
            })
            .map(|f| Row {
                category: Category::Functions,
                label: crate::symbols::user_name(program, knowledge, f.start)
                    .unwrap_or(&f.name)
                    .to_owned(),
                detail: format!("0x{:x}–0x{:x}, analysis name {}", f.start, f.end, f.name),
                address: Some(f.start),
                length: f.end.saturating_sub(f.start),
            })
            .collect(),
    );
    section(
        Category::Data,
        "Data",
        program
            .data
            .iter()
            .filter(|d| {
                matches(
                    crate::symbols::user_name(program, knowledge, d.address).unwrap_or(&d.label),
                    &d.display,
                    d.address,
                ) || matches(&d.label, "", d.address)
            })
            .map(|d| Row {
                category: Category::Data,
                label: crate::symbols::user_name(program, knowledge, d.address)
                    .unwrap_or(&d.label)
                    .to_owned(),
                detail: format!("0x{:x}: {}", d.address, d.display),
                address: Some(d.address),
                length: d.bytes.len() as u64,
            })
            .collect(),
    );
    let mut types: Vec<_> = program.types.iter().collect();
    types.sort_by_key(|(_, def)| def.name.to_lowercase());
    section(
        Category::Types,
        "Types",
        types
            .into_iter()
            .filter(|(_, def)| query.is_empty() || def.name.to_lowercase().contains(&query))
            .map(|(id, def)| Row {
                category: Category::Types,
                label: def.name.clone(),
                detail: match program.types.def_size(id, program.layout) {
                    Ok(size) => format!("{} · 0x{size:x}", def.kind.keyword()),
                    Err(_) => def.kind.keyword().to_owned(),
                },
                address: Some(id.0.into()),
                length: 0,
            })
            .collect(),
    );
    if let Some(knowledge) = knowledge {
        section(
            Category::Annotations,
            "Annotations",
            knowledge
                .annotations(program)
                .filter(|(location, property, value)| {
                    matches(value, property.label(), location.virtual_address)
                })
                .map(|(location, property, value)| Row {
                    category: Category::Annotations,
                    label: crate::knowledge::annotation_preview(value),
                    detail: format!(
                        "{} annotation at 0x{:x}: {value}",
                        property.label(),
                        location.virtual_address
                    ),
                    address: Some(location.virtual_address),
                    length: 1,
                })
                .collect(),
        );
    }
    let region_labels = crate::memory_labels::labels(
        program
            .regions
            .iter()
            .map(|r| (program.address_space.as_str(), r.name.as_str(), r.start)),
    );
    section(
        Category::Regions,
        "Memory regions",
        program
            .regions
            .iter()
            .enumerate()
            .filter(|(i, r)| matches(&region_labels[*i], "", r.start))
            .map(|(i, r)| Row {
                category: Category::Regions,
                label: region_labels[i].clone(),
                detail: format!("0x{:x}..0x{:x}", r.start, r.end().unwrap_or(r.start)),
                address: Some(r.start),
                length: r.length,
            })
            .collect(),
    );
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selection_matches_overlapping_categories_and_groups_collapse_independently() {
        let program = kirin_domain::program::sample();
        let inventory = rows(&program, "");
        let at = |address| {
            inventory
                .iter()
                .filter(|row| row.contains(address))
                .map(|row| row.label.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(at(0x1001), vec!["main", ".text"]);
        assert_eq!(at(0x1045), vec!["helper", ".text"]);
        assert_eq!(at(0x2001), vec!["greeting", ".rodata"]);
        assert_eq!(at(0x107f), vec![".text"]);
        assert!(at(0x1080).is_empty());
        assert!(
            !rows(&program, "helper")
                .iter()
                .any(|row| row.contains(0x1001))
        );
        for collapsed in [
            BTreeSet::from([Category::Functions]),
            BTreeSet::from([Category::Functions, Category::Regions]),
        ] {
            let visible = visible_indices(&inventory, &collapsed);
            assert!(visible.iter().any(|&i| inventory[i].label == "greeting"));
            for row in &inventory {
                if row.address.is_none() {
                    assert!(visible.iter().any(|&i| inventory[i].label == row.label));
                }
            }
            assert!(
                visible.iter().all(|&i| inventory[i].address.is_none()
                    || !collapsed.contains(&inventory[i].category))
            );
        }
        let high = Row {
            category: Category::Regions,
            label: String::new(),
            detail: String::new(),
            address: Some(u64::MAX),
            length: 1,
        };
        assert!(high.contains(u64::MAX));
        assert!(!high.contains(0));
    }
    #[test]
    fn filters_content_and_addresses_and_removes_empty_categories() {
        let program = kirin_domain::program::sample();
        let helper = rows(&program, "HELPER");
        assert_eq!(helper.len(), 2);
        assert_eq!(helper[1].address, Some(0x1040));
        assert_eq!(rows(&program, "0x1040")[1].address, Some(0x1040));
        assert_eq!(rows(&program, "Hello")[1].address, Some(0x2000));
        assert!(rows(&program, "no such symbol").is_empty());
    }
}
