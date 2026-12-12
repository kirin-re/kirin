//! Domain types of Kirin.
//!
//! This crate contains the domain types that the other Kirin crates share.
//!
//! The central type is [`program::Program`], an immutable snapshot of one analysis of a program.
//! Each new analysis result is a new snapshot. Locations and selections, memory blocks, data types,
//! and decompiler output each have a module of their own.
//!
//! The crate does no I/O and does not depend on the engine or on UI code.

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
