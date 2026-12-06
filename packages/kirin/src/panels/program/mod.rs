//! The program view, which shows a program's bytes, code and data as a linear listing or as a
//! graph, with a minimap beside the listing.
pub mod analysis_notice;
pub mod graph;
pub mod linear;
mod menu;
pub mod model;
mod panel;

pub use panel::{KIND, create, exists, model, navigate, register, select, source};

/// Erases a view's type, for lists of views of different kinds.
pub(crate) trait Boxed: zgui::prelude::IntoView + Sized + 'static {
    fn boxed(self) -> zgui::prelude::AnyView {
        zgui::prelude::AnyView::new(self)
    }
}
impl<T: zgui::prelude::IntoView + 'static> Boxed for T {}
