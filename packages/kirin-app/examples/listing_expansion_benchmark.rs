//! Listing expansion benchmark.
//!
//! This benchmark compares collapsing synthetic arrays one at a time with one batched `set_folds`
//! call.
//!
//! Only the fold changes are timed. Building and cloning the listing and computing the minimap are
//! excluded.

use kirin_app::program_view::linear::{FoldKind, Listing};
use kirin_core::{
    data::{DataType, Scalar},
    program::{DefinedData, Region},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Instant,
};

fn main() {
    let count = 10_000u64;
    let mut program = kirin_core::program::sample();
    program.instructions.clear();
    program.functions.clear();
    std::sync::Arc::make_mut(&mut program.data).clear();
    program.memory.clear();
    program.regions = vec![Region {
        name: "arrays".into(),
        start: 0x1000,
        length: count * 32,
        readable: true,
        writable: false,
        executable: false,
    }];

    for index in 0..count {
        std::sync::Arc::make_mut(&mut program.data).push(DefinedData {
            address: 0x1000 + index * 32,
            bytes: vec![7; 32],
            label: format!("array_{index}"),
            display: String::new(),
            kind: DataType::Array {
                element: Scalar::Unsigned(1),
                count: 32,
            },
        });
    }

    let original = Listing::new(&program).unwrap();
    let arrays: BTreeSet<_> = program.data.iter().map(|d| d.address).collect();
    let mut individual = original.clone();
    let start = Instant::now();

    for address in &arrays {
        assert!(individual.set_item_expanded(*address, false));
    }

    let individual_time = start.elapsed();
    let mut batch = original.clone();
    let start = Instant::now();

    let choices: BTreeMap<_, _> = arrays
        .iter()
        .map(|address| ((FoldKind::Item, *address), false))
        .collect();
    assert!(batch.set_folds(&choices));
    let batch_time = start.elapsed();
    assert_eq!(individual.len(), batch.len());

    for address in &arrays {
        assert_eq!(
            individual.row_for_address(*address),
            batch.row_for_address(*address)
        );
    }

    println!(
        "{count} synthetic arrays; expansion only (excludes construction, clone and minimap): individual {individual_time:?}, batched {batch_time:?}"
    );
}
