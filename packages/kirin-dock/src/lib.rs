//! A docking layout for zgui, made of tab groups in nested splits.
//!
//! Tabs can be dragged between groups, into new splits beside a group, and along an edge of the
//! whole dock. Each group has a tab search and a menu. When the dock resizes, the largest part of
//! each split takes the change and the others keep their lengths.
//!
//! The dock only knows panels by [`PanelId`]. A [`Dock`] holds the layout in signals, and a
//! [`DockArea`] shows it, asking the [`DockHost`] for each panel's title and content. A panel's
//! view is mounted once and only moved for as long as the panel stays in the same dock.

mod dock;
mod host;
mod model;
pub(crate) mod view;

pub use dock::Dock;
pub use host::DockHost;
pub use model::place::{Edge, Place};
pub use model::state::DockState;
pub use view::{DockArea, DockAreaProps};

/// A panel, as the host names it. The dock compares and stores ids and nothing else.
pub type PanelId = u64;
