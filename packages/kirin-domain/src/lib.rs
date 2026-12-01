//! Semantic program data and immutable analysis snapshots.
//!
//! This crate has no window, runtime, engine, or filesystem dependencies.
//! Virtual addresses stay qualified by image identity and address space.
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
