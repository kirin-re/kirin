//! Derived program facts that can be rebuilt at any time.
//!
//! - `open` opens programs and manages the analysis cache.
//! - `decode` decodes known functions in the background.
//! - `data` types data from loader evidence and memory accesses.
//! - `signatures` writes signature files from named functions.

pub mod data;
pub mod decode;
pub mod open;
pub mod signatures;
