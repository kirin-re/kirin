//! Analysis facts derived from the program.
//!
//! Kirin can rebuild them from the program at any time.
//!
//! - `open` opens programs and manages the analysis cache.
//! - `decode` decodes known functions in the background.
//! - `peripherals` applies the SVD file of the analysis options.
//! - `signatures` writes signature files from named functions.

pub mod decode;
pub mod open;
pub mod peripherals;
pub mod signatures;
