//! Semantic program data and immutable analysis snapshots.
//!
//! This crate has no window, runtime, engine, or filesystem dependencies.
//! Virtual addresses stay qualified by image identity and address space.
pub mod data;
mod location;
pub mod program;
pub mod pseudocode;
pub mod raw_image;
pub use location::{Location, Selection};
