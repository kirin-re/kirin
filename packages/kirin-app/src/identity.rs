//! Panel instance IDs.
//!
//! Kirin gives each persisted panel instance a unique ID.

use std::{collections::BTreeSet, sync::Mutex};
// Next ID to try, plus the set of IDs that are already allocated or reserved.
static IDS: Mutex<(u64, BTreeSet<u64>)> = Mutex::new((1, BTreeSet::new()));

/// Returns a nonzero panel ID that is neither allocated nor reserved.
///
/// The search wraps around to 1 after `u64::MAX` and skips the IDs that are taken.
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
/// If `saved` is `None` or zero, returns a fresh ID from [`allocate`] instead.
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
