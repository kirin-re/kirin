//! The region editor and memory map.
//!
//! The Memory regions window uses it to edit the project, and the raw-import wizard uses it to edit
//! a local draft. The host saves the layout that [`RegionEditor::on_commit`] passes to it, then
//! reports the outcome with [`RegionEditor::finished`].

mod chips;
mod detail;
mod form;
mod list;
mod map;
mod model;
mod page;
mod view;

pub use model::{FileChoice, Options, RegionEditor};
pub use view::RegionEditorViewProps;
