//! The graph presentation of a function, along with two parts the listing shares with it: text
//! selection and assembly token colours.
//!
//! # Using it from the program view
//!
//! The program view's model creates a [`GraphState`] with [`GraphState::new`] and keeps it for as
//! long as the view exists. Each time the view mounts, it shows the state with a `GraphView`:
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
//! The view stores the camera in its navigation history and session. It reads the camera with
//! [`GraphState::camera`] when taking a snapshot and restores it with [`GraphState::set_camera`].
//!
//! The view's keys drive the graph through [`GraphState`]. It calls [`center`](GraphState::center)
//! after navigating or when another panel changes the selection, [`reveal`](GraphState::reveal)
//! after moving the cursor, and [`present`](GraphState::present) when switching to Graph. The zoom
//! keys call [`zoom`](GraphState::zoom), Copy calls [`copy_text`](GraphState::copy_text), and a
//! change of the address selection clears [`text_selection`](GraphState::text_selection). Camera
//! moves requested before the function is laid out wait until it is.
//!
//! Listing rows use `SelectableText` with their own [`TextSelection`], and [`assembly_style`] for
//! token colours.
//!
//! # Drawing
//!
//! At [`camera::DETAIL_SCALE`] and above, blocks are elements. Only blocks and rows near the view
//! are mounted, inside one layer that moves by whole device pixels. Panning moves what is already
//! built and keeps text on the glyph atlas, and zooming lays the blocks out again at the new font
//! size.
//!
//! Edges at every zoom, and whole blocks below that scale, are painted by custom elements, one per
//! colour. Below the scale, a block's text becomes bars coloured by token kind. The painted area
//! extends a screen beyond the view on every side, so panning within it paints nothing new.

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
