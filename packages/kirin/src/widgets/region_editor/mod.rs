//! The region editor edits a memory layout and shows its memory map.
//!
//! The Memory regions window uses the editor to edit the project, and the raw-import wizard uses it
//! to edit a local draft. The host saves the layout that [`RegionEditor::on_commit`] passes to it
//! and then reports the outcome with [`RegionEditor::finished`].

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
