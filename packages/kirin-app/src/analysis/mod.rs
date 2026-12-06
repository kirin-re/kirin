//! Derived program facts that can be rebuilt at any time.
//!
//! - `open` opens programs and manages the analysis cache.
//! - `decode` decodes known functions in the background.
//! - `data` types data from loader evidence and memory accesses.
//! - `peripherals` applies the SVD file of the analysis options.
//! - `signatures` writes signature files from named functions.

pub mod data;
pub mod decode;
pub mod open;
pub mod peripherals;
pub mod signatures;
