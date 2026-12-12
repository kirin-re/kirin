//! Analysis facts derived from the program.
//!
//! Analysis facts are derived from the program, so Kirin can rebuild them at any time.
//!
//! - `open` opens programs and manages the analysis cache.
//! - `decode` decodes known functions in the background.
//! - `peripherals` applies the SVD file of the analysis options.
//! - `signatures` writes signature files from named functions.

pub mod decode;
pub mod open;
pub mod peripherals;
pub mod signatures;
