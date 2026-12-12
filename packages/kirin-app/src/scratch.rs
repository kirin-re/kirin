//! Unique temporary file names for tests.
//!
//! Tests give their temporary files unique names with [`unique`].

use std::sync::atomic::{AtomicU64, Ordering};

/// Returns a file-name fragment that no other call in any running process returns.
///
/// The fragment combines the process ID, a per-process counter, and the current time.
/// Each call takes a new counter value, so two calls differ even when the clock reads the
/// same time. That can happen when tests run in parallel.
#[doc(hidden)]
pub fn unique() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let time = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!(
        "{}-{}-{time}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}
