//! Core domain types and immutable analysis snapshots.
//!
//! Pure data models shared across Kirin (programs, memory blocks, types,
//! locations, and decompiler output) with no I/O, engine, or UI dependencies.

pub mod analysis;
pub mod bytes;
pub mod data;
pub mod decompiler;
pub mod encoding;
pub mod linkage;
pub mod load_address_guess;
pub mod program;
pub mod raw_image;
pub mod types;

mod location;
mod raw_targets;

pub use location::{Location, Selection};
