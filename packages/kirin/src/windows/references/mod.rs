//! The references table, used both by the References window and by the References tab of the
//! Context panel.

mod rows;
mod table;
mod window;

pub use table::{ReferenceTable, ReferenceTableViewProps};
pub use window::open;
