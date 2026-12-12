//! Program view of bytes, code, and data as a listing or graph.
//!
//! The program view shows the bytes, code, and data of a program as a linear listing or as a graph.
//! A minimap is shown beside the listing.
pub mod analysis_notice;
pub mod graph;
pub mod linear;
mod menu;
pub mod model;
mod panel;

pub use panel::{KIND, create, model, navigate, register, select, source};

/// Erases the type of a view so that views of different kinds can be put in one list.
pub(crate) trait Boxed: zgui::prelude::IntoView + Sized + 'static {
    fn boxed(self) -> zgui::prelude::AnyView {
        zgui::prelude::AnyView::new(self)
    }
}
impl<T: zgui::prelude::IntoView + 'static> Boxed for T {}
