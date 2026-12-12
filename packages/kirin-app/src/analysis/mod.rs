//! Analysis facts derived from the program.
//!
//! Kirin can rebuild them from the program at any time.
//!
//! - `open` opens programs and manages the analysis cache.
//! - `messages` turns analysis errors and notes into text for the user.
//! - `decode` decodes known functions in the background.
//! - `peripherals` applies the SVD file of the analysis options.
//! - `signatures` writes signature files from named functions.

pub mod decode;
pub mod messages;
pub mod open;
pub mod peripherals;
pub mod signatures;
