//! Core domain types and immutable analysis snapshots.
//!
//! These modules define the data models that the other Kirin crates share, such as programs,
//! memory blocks, types, locations, and decompiler output. The crate does no I/O and depends
//! on no engine or UI code.

pub mod analysis;
pub mod bytes;
pub mod data;
pub mod decompiler;
pub mod encoding;
pub mod linkage;
pub mod program;
pub mod raw_image;
pub mod types;

mod location;

pub use location::{Location, Selection};
