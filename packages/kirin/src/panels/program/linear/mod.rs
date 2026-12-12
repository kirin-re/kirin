//! The linear listing, which shows every row of a program in address order.
//!
//! Only the rows on screen are built. That keeps the listing fast for programs with millions of
//! rows.

pub mod arrows;
mod cells;
pub mod columns;
pub mod content;
mod gutter;
pub mod hover;
mod minimap;
pub mod raw;
mod row;
pub mod scroll;
mod scrollbar;
pub mod state;
mod sticky;
mod view;
pub mod viewport;

pub use view::LinearListingProps;
