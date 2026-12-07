//! Views of the dock: the area, the group frames and tab bars, the panel bodies, the dividers, and
//! the feedback drawn during a drag.

pub(crate) mod area;
mod body;
mod close_slot;
mod controls;
mod dock_area;
mod drag;
mod drag_ghost;
mod drop_overlay;
mod empty_center;
mod frame;
mod group_menu;
mod insert_marker;
mod search_row;
mod splitter;
mod strip;
mod tab;
mod tab_search;
mod tab_title;

pub use dock_area::{DockArea, DockAreaProps};
