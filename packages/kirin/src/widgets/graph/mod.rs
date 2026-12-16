//! Shared graph camera, motion, painting, overview, and toolbar primitives.

pub mod camera;
pub mod layers;
pub mod motion;
pub mod overview;
pub mod scene;
pub mod toolbar;
pub mod viewport;

pub use camera::Camera;
pub use layers::PaintLayers;
pub use overview::OverviewProps;
pub use scene::{Marks, edge_marks};
pub use toolbar::GraphToolbarProps;
pub use viewport::{GraphViewport, px};

/// Installs the shared base stylesheet for graph surfaces, toolbars, and overviews.
pub fn install_stylesheet() {
    zgui::prelude::install_stylesheet("kirin-graph-base", include_str!("graph.css"));
}
