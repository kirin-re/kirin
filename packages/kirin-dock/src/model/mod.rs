//! The layout as plain values: the split trees, the side docks and where everything is drawn.
//!
//! None of this code uses the reactive runtime, so all of it can be tested without a window.

pub mod adapt;
pub mod geometry;
pub mod ops;
pub mod place;
pub mod state;
pub mod targets;
pub mod tree;
