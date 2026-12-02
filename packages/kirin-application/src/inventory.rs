//! Virtualizable sidebar inventory rows (functions, imports, exports, strings, labels).
use kirin_domain::program::Program;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Category {
    /// Functions and the labels in executable memory.
    Code,
    Data,
    Annotations,
    Regions,
    /// User types; a row's `address` is its type identity, not an address.
    Types,
    /// Inventory's parent group of Imports, Exports, Code and Data; it
    /// has no rows of its own.
    Symbols,
    Imports,
    Exports,
}

/// The kind of symbol an inventory row names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Symbol {
    Function,
    /// A function a signature file named (`Program::library_functions`).
    Library,
    Data,
    String,
    /// A name on an address that is not a function or data item.
    Label,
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
    /// What kind of symbol the row names, for its icon; `None` for rows
    /// that are not symbols (annotations, types, regions, group titles).
    pub symbol: Option<Symbol>,
    pub label: String,
    pub detail: String,
    /// Shown in place of the address: an import's library.
    pub aside: Option<String>,
    /// Whether the address starts a function, so going there selects it.
    pub function: bool,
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
    let linkage = crate::linkage::resolve(program);
    // Imports and exports keep the icon of what they are (a stub is a
    // function, a slot data), so functions and data stay distinct; their
    // subgroup and the library name say how they are linked.
    let data_symbol = |address: u64| {
        let index = program.data.partition_point(|data| data.address < address);
        match program
            .data
            .get(index)
            .filter(|data| data.address == address)
        {
            Some(data) if matches!(data.kind, kirin_domain::data::DataType::String(_)) => {
                Symbol::String
            }
            _ => Symbol::Data,
        }
    };
    let function_ends: std::collections::HashMap<u64, u64> =
        program.functions.iter().map(|f| (f.start, f.end)).collect();
    let mut result = Vec::new();
    let mut section = |category: Category, title: &str, entries: Vec<Row>| {
        if !entries.is_empty() {
            result.push(Row {
                symbol: None,
                aside: None,
                function: false,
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
        Category::Imports,
        "Imports",
        linkage
            .imports
            .iter()
            .filter_map(|reached| {
                let import = &program.linkage.imports[reached.import];
                let library = import.library.as_deref().unwrap_or("");
                (matches(import.display(), library, reached.address)
                    || matches(&import.name, "", reached.address))
                .then(|| Row {
                    symbol: Some(if reached.function {
                        Symbol::Function
                    } else {
                        Symbol::Data
                    }),
                    aside: import.library.as_deref().map(crate::linkage::short_library),
                    function: reached.function,
                    category: Category::Imports,
                    label: import.display().to_owned(),
                    detail: format!(
                        "{}Imported{}; {} at 0x{:x}",
                        import
                            .demangled
                            .as_ref()
                            .map(|_| format!("{}; ", import.name))
                            .unwrap_or_default(),
                        import
                            .library
                            .as_ref()
                            .map(|library| format!(" from {library}"))
                            .unwrap_or_default(),
                        if reached.function { "stub" } else { "slot" },
                        reached.address
                    ),
                    address: Some(reached.address),
                    length: match function_ends.get(&reached.address) {
                        Some(end) => end.saturating_sub(reached.address),
                        None => program.layout.pointer_bytes.into(),
                    },
                })
            })
            .collect(),
    );
    section(
        Category::Exports,
        "Exports",
        program
            .linkage
            .exports
            .iter()
            .filter(|export| {
                matches(export.display(), "", export.address)
                    || matches(&export.name, "", export.address)
            })
            .map(|export| {
                let end = function_ends.get(&export.address);
                Row {
                    symbol: Some(if end.is_some() {
                        Symbol::Function
                    } else {
                        data_symbol(export.address)
                    }),
                    aside: None,
                    function: end.is_some(),
                    category: Category::Exports,
                    label: export.display().to_owned(),
                    detail: format!("Exported as {} at 0x{:x}", export.name, export.address),
                    address: Some(export.address),
                    length: end.map_or(1, |end| end.saturating_sub(export.address)),
                }
            })
            .collect(),
    );
    // Labels: the user's names and the loader's symbols on addresses that
    // are not a function's start or a data item, which list their names.
    let executable = |address: u64| {
        program
            .regions
            .iter()
            .any(|region| region.executable && region.contains(address))
    };
    let mut labels: std::collections::BTreeMap<u64, &str> = program
        .labels
        .iter()
        .map(|(address, name)| (*address, name.as_str()))
        .collect();
    if let Some(knowledge) = knowledge {
        for (location, property, value) in knowledge.annotations(program) {
            if property == crate::knowledge::Property::Name && !value.is_empty() {
                labels.insert(location.virtual_address, value);
            }
        }
    }
    labels.retain(|address, _| {
        !function_ends.contains_key(address)
            && program
                .data
                .binary_search_by_key(address, |data| data.address)
                .is_err()
    });
    let label_row = |category: Category, address: u64, name: &str| {
        let length = program
            .instructions
            .binary_search_by_key(&address, |i| i.address)
            .map_or(1, |index| program.instructions[index].bytes.len() as u64);
        let detail = match program.function_at(address) {
            Some(function) => format!(
                "Label at 0x{address:x} in {}",
                crate::symbols::name(program, knowledge, function.start).unwrap_or(&function.name)
            ),
            None => format!("Label at 0x{address:x}"),
        };
        Row {
            symbol: Some(Symbol::Label),
            aside: None,
            function: false,
            category,
            label: name.to_owned(),
            detail,
            address: Some(address),
            length: length.max(1),
        }
    };
    let mut code: Vec<(u64, Row)> = program
        .functions
        .iter()
        .filter(|f| {
            matches(
                crate::symbols::user_name(program, knowledge, f.start).unwrap_or(&f.name),
                &f.name,
                f.start,
            )
        })
        .map(|f| {
            let matched = program.library_functions.get(&f.start);
            let mut detail = format!("0x{:x}–0x{:x}, analysis name {}", f.start, f.end, f.name);
            if let Some(matched) = matched {
                detail = format!("{detail}, {}", matched.describe());
            }
            (
                f.start,
                Row {
                    symbol: Some(if matched.is_some() {
                        Symbol::Library
                    } else {
                        Symbol::Function
                    }),
                    aside: None,
                    function: true,
                    category: Category::Code,
                    label: crate::symbols::user_name(program, knowledge, f.start)
                        .unwrap_or(&f.name)
                        .to_owned(),
                    detail,
                    address: Some(f.start),
                    length: f.end.saturating_sub(f.start),
                },
            )
        })
        .collect();
    let mut data_labels = Vec::new();
    for (address, name) in &labels {
        if !matches(name, "", *address) {
            continue;
        }
        if executable(*address) {
            code.push((*address, label_row(Category::Code, *address, name)));
        } else {
            data_labels.push((*address, label_row(Category::Data, *address, name)));
        }
    }
    code.sort_by_key(|(address, row)| (*address, !row.function));
    section(
        Category::Code,
        "Code",
        code.into_iter().map(|(_, row)| row).collect(),
    );
    let mut data: Vec<(u64, Row)> = program
        .data
        .iter()
        .filter(|d| {
            matches(
                crate::symbols::label(program, knowledge, d.address).unwrap_or(&d.label),
                &d.display,
                d.address,
            ) || matches(&d.label, "", d.address)
        })
        .map(|d| {
            (
                d.address,
                Row {
                    symbol: Some(
                        if matches!(d.kind, kirin_domain::data::DataType::String(_)) {
                            Symbol::String
                        } else {
                            Symbol::Data
                        },
                    ),
                    aside: None,
                    function: false,
                    category: Category::Data,
                    label: crate::symbols::label(program, knowledge, d.address)
                        .unwrap_or(&d.label)
                        .to_owned(),
                    detail: format!("0x{:x}: {}", d.address, d.display),
                    address: Some(d.address),
                    length: d.bytes.len() as u64,
                },
            )
        })
        .chain(data_labels)
        .collect();
    data.sort_by_key(|(address, _)| *address);
    section(
        Category::Data,
        "Data",
        data.into_iter().map(|(_, row)| row).collect(),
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
                symbol: None,
                aside: None,
                function: false,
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
                    symbol: None,
                    aside: None,
                    function: false,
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
        "Regions",
        program
            .regions
            .iter()
            .enumerate()
            .filter(|(i, r)| matches(&region_labels[*i], "", r.start))
            .map(|(i, r)| Row {
                symbol: None,
                aside: None,
                function: false,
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
    fn labels_are_listed_with_code_or_data_where_they_are() {
        let mut program = kirin_domain::program::sample();
        let main = program.functions[0].start;
        let inner = program.instructions[1].address;
        let data = program.data[0].address;
        program.labels.insert(inner, "loop".into());
        program.labels.insert(0x2030, "table".into());
        // Function starts and data items have rows of their own.
        program.labels.insert(main, "ignored".into());
        program.labels.insert(data, "ignored".into());
        let rows = rows(&program, "");
        let listed = |category: Category| -> Vec<(&str, Option<Symbol>)> {
            rows.iter()
                .filter(|row| row.category == category && row.address.is_some())
                .map(|row| (row.label.as_str(), row.symbol))
                .collect()
        };
        let code = listed(Category::Code);
        assert!(code.contains(&("loop", Some(Symbol::Label))));
        assert!(!code.contains(&("ignored", Some(Symbol::Label))));
        assert!(rows.iter().any(|row| row.label.starts_with("Code (")));
        let data = listed(Category::Data);
        assert!(data.contains(&("table", Some(Symbol::Label))));
        // The data item takes the label as its name; no second row.
        assert_eq!(
            data.iter().filter(|(name, _)| *name == "ignored").count(),
            1
        );
        assert!(!data.contains(&("ignored", Some(Symbol::Label))));
        // In address order, after the function starting before them.
        let at = |name: &str| rows.iter().position(|row| row.label == name).unwrap();
        assert!(at(&program.functions[0].name) < at("loop"));
    }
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
            BTreeSet::from([Category::Code]),
            BTreeSet::from([Category::Code, Category::Regions]),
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
            symbol: None,
            aside: None,
            function: false,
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
    fn imports_and_exports_read_demangled_and_filter_by_either_name() {
        use kirin_domain::linkage::{Export, Import, Linkage, SymbolKind};
        let mut program = kirin_domain::program::sample();
        let exported = program.functions[1].start;
        program.linkage = Linkage {
            imports: vec![Import {
                name: "__ZNSt3__14coutE".into(),
                library: Some("/usr/lib/libc++.1.dylib".into()),
                kind: SymbolKind::Data,
                slot: Some(0x9000),
                stub: None,
                demangled: Some("std::__1::cout".into()),
                address: None,
            }],
            exports: vec![Export {
                name: "_ZN3app4mainEv".into(),
                address: exported,
                kind: SymbolKind::Function,
                demangled: Some("app::main".into()),
            }],
            notes: vec![],
        };
        let labels = |query| -> Vec<(Category, String)> {
            rows(&program, query)
                .into_iter()
                .filter(|row| {
                    matches!(row.category, Category::Imports | Category::Exports)
                        && row.address.is_some()
                })
                .map(|row| (row.category, row.label))
                .collect()
        };
        let both = vec![
            (Category::Imports, "std::__1::cout".to_owned()),
            (Category::Exports, "app::main".to_owned()),
        ];
        assert_eq!(labels(""), both);
        assert_eq!(labels("cout"), both[..1]);
        assert_eq!(labels("14coute"), both[..1]);
        assert_eq!(labels("4mainev"), both[1..]);
    }

    #[test]
    fn imports_and_exports_are_listed_and_marked_among_functions() {
        use kirin_domain::linkage::{Export, Import, Linkage, SymbolKind};
        let mut program = kirin_domain::program::sample();
        let stub = program.functions[0].clone();
        let exported = program.functions[1].start;
        program.linkage = Linkage {
            imports: vec![Import {
                name: stub.name.clone(),
                library: Some("libc.so.6".into()),
                kind: SymbolKind::Function,
                slot: Some(0x9000),
                stub: None,
                demangled: None,
                address: None,
            }],
            exports: vec![Export {
                name: "entry_point".into(),
                address: exported,
                kind: SymbolKind::Function,
                demangled: None,
            }],
            notes: vec![],
        };
        let all = rows(&program, "");
        let import = all
            .iter()
            .find(|row| row.category == Category::Imports && row.address.is_some())
            .unwrap();
        assert_eq!(import.address, Some(stub.start));
        assert_eq!(import.aside.as_deref(), Some("libc"));
        assert!(import.function);
        let export = all
            .iter()
            .find(|row| row.category == Category::Exports && row.address.is_some())
            .unwrap();
        assert_eq!(
            (export.label.as_str(), export.address),
            ("entry_point", Some(exported))
        );
        let symbol_at = |address| {
            all.iter()
                .find(|row| row.category == Category::Code && row.address == Some(address))
                .and_then(|row| row.symbol)
        };
        assert_eq!(symbol_at(stub.start), Some(Symbol::Function));
        assert_eq!(import.symbol, Some(Symbol::Function));
        assert_eq!(symbol_at(exported), Some(Symbol::Function));
        assert_eq!(export.symbol, Some(Symbol::Function));
        // Library names match the filter.
        assert!(
            rows(&program, "libc")
                .iter()
                .any(|row| row.category == Category::Imports)
        );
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
