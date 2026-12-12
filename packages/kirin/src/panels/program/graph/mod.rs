//! Graph presentation of a function.
//!
//! The graph presentation shows a function. This module also contains two parts that the listing
//! uses: text selection and assembly token colors.
//!
//! # Using it from the program view
//!
//! The model of the program view creates a [`GraphState`] with [`GraphState::new`] and keeps it for
//! as long as the view exists. Each time the view mounts, it shows the state with a `GraphView`:
//!
//! ```ignore
//! view! {
//!     GraphView(
//!         state = model.graph,
//!         program = program,        // Signal<Shared<Program>>
//!         knowledge = knowledge,    // Signal<Option<Shared<Knowledge>>>
//!         selection = selection,    // Signal<Selection>; its location is the cursor
//!         requests = Rc::new(move |request| match request { /* Request::* */ }),
//!         row_menu = Rc::new(move |address| program_menu(address)),
//!         on_camera_changed = Some(Rc::new(move |camera| save_session(camera))),
//!     )
//! }
//! ```
//!
//! The view stores the camera in its navigation history and session, and restores a stored camera
//! with [`GraphState::set_camera`].
//!
//! The view calls [`center`](GraphState::center) after navigating or when another panel changes the
//! selection, and [`reveal`](GraphState::reveal) after the cursor moves. It calls
//! [`present`](GraphState::present) when it switches to Graph. The zoom keys call
//! [`zoom`](GraphState::zoom), Copy calls [`copy_text`](GraphState::copy_text), and a change of the
//! address selection clears [`text_selection`](GraphState::text_selection). Camera moves requested
//! before the function is laid out wait until it is.
//!
//! Listing rows use `SelectableText` with their own [`TextSelection`] and take their token colors
//! from [`assembly_style`].
//!
//! # Drawing
//!
//! At [`camera::DETAIL_SCALE`] and above, blocks are elements. Only the blocks and rows near the
//! view are mounted in one container that moves in whole device pixels. Panning moves what is
//! already built. A zoom in progress scales what is laid out, and a settled zoom lays the blocks
//! out again at the new font size.
//!
//! Edges are painted at every zoom, and whole blocks are painted below that scale. Both are painted
//! by custom elements, one for each color. Below the scale, the text of a block is drawn as bars
//! colored by token kind. The painted area reaches one screen beyond the view on every side, so
//! panning within it needs no repaint.

pub mod assembly_style;
mod block;
pub mod camera;
mod context;
mod edge_label;
pub mod host;
mod layers;
pub mod motion;
mod overview;
mod scene;
mod state;
pub mod text_selection;
mod toolbar;
mod view;

pub use camera::Camera;
pub use context::Request;
pub use state::GraphState;
pub use text_selection::{Links, TextSelection};
pub use view::GraphViewProps;
