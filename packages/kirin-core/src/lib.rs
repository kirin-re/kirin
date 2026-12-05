//! Core domain types and immutable analysis snapshots.
//!
//! Pure data models shared across Kirin—programs, memory blocks, types,
//! locations, and decompiler output—with no I/O, engine, or UI dependencies.
pub mod analysis;
pub mod bytes;
pub mod data;
pub mod decompiler;
pub mod encoding;
pub mod linkage;
pub mod load_address_guess;
mod location;
pub mod program;
pub mod raw_image;
mod raw_targets;
pub mod types;
pub use location::{Location, Selection};
