//! Assertion lookup benchmark.
//!
//! Times `Project::assertion` lookups on a snapshot of the project file given as the first
//! argument.

use kirin_project::Store;
use std::{hint::black_box, path::Path, time::Instant};

fn main() {
    let path = std::env::args().nth(1).expect("project path");
    let project = Store::open(Path::new(&path)).unwrap().snapshot().unwrap();
    let keys: Vec<_> = project.assertions().map(|(key, _)| key).collect();
    assert!(!keys.is_empty());
    let mut queries = Vec::new();

    for i in 0..1000 {
        let key = keys[i * keys.len() / 1000];
        queries.push(key.clone());
        let mut missing = key.clone();
        missing.property = "benchmark.missing".into();
        queries.push(missing);
    }
    let start = Instant::now();
    let mut found = 0;

    for key in &queries {
        found += usize::from(black_box(project.assertion(black_box(key))).is_some());
    }
    println!(
        "{} assertions; {} lookups ({} hits): {:?}",
        keys.len(),
        queries.len(),
        found,
        start.elapsed()
    );
}
