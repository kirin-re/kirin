//! Names for temporary files that tests create.

use std::sync::atomic::{AtomicU64, Ordering};

/// A name part no other call in any running process shares: the process,
/// a count within it, and the time. Tests run in parallel, and macOS reads
/// the time in microseconds, so the time alone gave two tests one file.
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
