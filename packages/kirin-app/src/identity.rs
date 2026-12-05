//! Allocates unique IDs for persisted panel instances.

use std::{collections::BTreeSet, sync::Mutex};
static IDS: Mutex<(u64, BTreeSet<u64>)> = Mutex::new((1, BTreeSet::new()));

/// Returns a fresh nonzero panel ID that no other panel holds or has reserved.
pub fn allocate() -> u64 {
    let mut ids = IDS.lock().expect("panel identity allocator poisoned");

    while ids.1.contains(&ids.0) {
        ids.0 = ids.0.checked_add(1).unwrap_or(1);
    }
    let id = ids.0;
    ids.1.insert(id);
    ids.0 = id.checked_add(1).unwrap_or(1);
    id
}

/// Marks `id` as taken so that [`allocate`] never returns it.
///
/// Zero is never a valid ID and is ignored.
pub fn reserve(id: u64) {
    if id != 0 {
        IDS.lock()
            .expect("panel identity allocator poisoned")
            .1
            .insert(id);
    }
}

/// Returns the saved panel ID after reserving it.
///
/// Allocates a fresh ID if nothing was saved or the saved ID is zero.
pub fn restore(saved: Option<u64>) -> u64 {
    if let Some(id) = saved.filter(|id| *id != 0) {
        reserve(id);
        id
    } else {
        allocate()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restored_extreme_ids_do_not_overflow_or_reuse_allocations() {
        reserve(u64::MAX);
        let first = allocate();
        let second = allocate();
        assert_ne!(first, second);
        assert_ne!(first, u64::MAX);
        assert_eq!(restore(Some(u64::MAX)), u64::MAX);
    }
}
