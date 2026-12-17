//! State model for a program view.
//!
//! Stores view state in signals so that it survives when the dock mounts a new panel view.
//! [`Panels::insert`](crate::state::panels::Panels::insert) creates the model under the panel's
//! reactive owner.

mod expansion;
mod navigation;
pub mod notes;
mod pcode;
mod publish;
mod signatures;
pub mod width;
mod zoom;

use std::path::PathBuf;
use std::sync::Arc;

use crate::widgets::graph::motion::Coast;
use crate::state::hub::WindowKey;
use crate::state::reactive::Shared;
use kirin_app::navigation::{PanelId, Presentation};
use kirin_app::pcode::Representation;
use kirin_app::program_view::ProgramView;
use kirin_app::program_view::linear::Listing;
use kirin_app::references::Index as References;
use kirin_core::Selection;
use kirin_core::note::Note;
use kirin_core::program::Program;
use zgui::prelude::*;
use zgui::view::TimeoutHandle;

pub use self::expansion::Expansion;
pub use self::navigation::Motion;
use self::notes::Notes;
pub use self::width::Width;
use crate::panels::program::linear::scroll::Scroll;
use crate::panels::program::linear::viewport::{Position, Viewport, shown_row_height};

/// Listing size and device scale, as the view last measured them.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Geometry {
    /// Visible height of the listing in CSS pixels.
    pub height: f32,
    /// Visible width of the listing in CSS pixels.
    pub width: f32,
    /// Device pixels per CSS pixel.
    pub scale: f32,
}

impl Default for Geometry {
    fn default() -> Self {
        Self {
            height: 0.0,
            width: 0.0,
            scale: 1.0,
        }
    }
}

/// Hover card in the listing previewing an address's target or references.
#[derive(Clone, Debug, PartialEq)]
pub struct Hover {
    /// Address that the card previews.
    pub address: u64,
    /// If true, the card previews the references to `address`. Otherwise, it previews the target.
    pub references: bool,
    /// Position of the card in window CSS pixels.
    pub x: f32,
    pub y: f32,
    /// Area of the hovered text as x, y, width, and height, or `None` for a button.
    ///
    /// Leaving this area hides the card. Buttons report when the pointer leaves them.
    pub area: Option<(f32, f32, f32, f32)>,
    /// If true, the card is shown after the hover delay.
    pub visible: bool,
    /// If true, the pointer has reached the card, and leaving it closes the card.
    pub entered: bool,
}

/// State for one program view, shared by its listing, graph, menus, and commands.
#[derive(Copy, Clone)]
pub struct ProgramModel {
    pub id: PanelId,
    /// Program, listing, references, and navigation of the view.
    pub view: RwSignal<ProgramView, LocalStorage>,
    /// File that the engine reads, or `None` until it is known. For a static-library member, this
    /// is the archive.
    pub source: RwSignal<Option<PathBuf>, LocalStorage>,
    /// Analysis notes for the view. The warnings button shows them.
    pub notes: RwSignal<Notes, LocalStorage>,
    /// Fixed end and free end of a keyboard or drag selection as `(anchor, head)`.
    pub anchor: RwSignal<Option<(u64, u64)>, LocalStorage>,
    /// Scroll position of the listing. It can be pending until a restored row is available.
    pub scroll: RwSignal<Scroll, LocalStorage>,
    /// Horizontal scroll offset in CSS pixels.
    pub left: RwSignal<f32, LocalStorage>,
    /// If true, the saved horizontal offset is applied once the content width is known.
    pub left_pending: RwSignal<bool, LocalStorage>,
    /// Controls whether the cursor is brought into view once the listing is measured.
    ///
    /// It is set after a presentation change or a linked selection.
    pub reveal_pending: RwSignal<bool, LocalStorage>,
    pub geometry: RwSignal<Geometry, LocalStorage>,
    /// Main window containing the view.
    pub window: RwSignal<Option<WindowKey>, LocalStorage>,
    pub hover: RwSignal<Option<Hover>, LocalStorage>,
    /// Timer for the pending show or hide of the hover card.
    pub hover_timer: StoredValue<Option<TimeoutHandle>, LocalStorage>,
    /// Extents of the content, measured off the UI thread.
    pub width: RwSignal<Width, LocalStorage>,
    /// Root node of the view while it is mounted. [`focus`](Self::focus) focuses it.
    pub root: StoredValue<Option<NodeRef>, LocalStorage>,
    /// Start of a row drag in window CSS pixels, while the primary button is held.
    pub drag: StoredValue<Option<(f32, f32)>, LocalStorage>,
    pub expansion: Expansion,
    // Narrow views of `view` are compared by identity so that readers wake only for what changed.
    pub program: Memo<Shared<Program>>,
    pub listing: Memo<Shared<Listing>>,
    pub references: Memo<Shared<References>>,
    pub selection: Memo<Selection>,
    pub presentation: Memo<Presentation>,
    /// Zoom of the listing as shown, from 0.6 to 3.
    pub zoom: Memo<f32>,
    /// Layout zoom level for listing rows, scaled visually by `zoom`.
    ///
    /// The layout zoom does not change during a zoom, as described in [`zoom`](mod@zoom).
    pub layout_zoom: Memo<f32>,
    /// Cursor, which is the free end of the selection.
    pub cursor: Memo<u64>,
    /// Text selected in the listing, including the highlight of the clicked token.
    pub text: crate::panels::program::graph::TextSelection,
    /// Camera and layout of the graph presentation.
    pub graph: crate::panels::program::graph::GraphState,
    /// Graph camera as last reported, for history and session saving.
    pub camera: RwSignal<crate::panels::program::graph::Camera, LocalStorage>,
    /// Motion easing listing wheel steps and zooms toward their targets.
    pub scroll_motion: crate::widgets::graph::motion::Tween,
    pub scroll_target: StoredValue<Option<Position>, LocalStorage>,
    /// Touchpad scroll tracker for the listing, coasting after fingers lift.
    pub inertia: crate::widgets::graph::motion::Inertia,
    pub zoom_motion: crate::widgets::graph::motion::Tween,
    pub zoom_target: StoredValue<Option<f32>, LocalStorage>,
    /// Anchor of the zoom in progress as x and y from the top left corner of the listing.
    pub zoom_gesture: RwSignal<Option<(f32, f32)>, LocalStorage>,
    /// Debounce that settles the zoom once zoom input pauses.
    pub zoom_settle: crate::widgets::graph::motion::Debounce,
    /// Frame clock of the mounted view. The motions run on it.
    pub timers: StoredValue<Option<Timers>, LocalStorage>,
    /// Saved prototypes for function headings, keyed by start address.
    pub saved_signatures: RwSignal<Arc<std::collections::BTreeMap<u64, String>>, LocalStorage>,
    /// Instruction representation shown in both Linear and Graph views.
    pub representation: RwSignal<Representation, LocalStorage>,
}

impl ProgramModel {
    /// Creates a new program view model displaying `view`.
    ///
    /// Must be called inside the panel's reactive owner (`app.panels.insert(ID, "program", ||
    /// ProgramModel::new(…))`).
    pub fn new(id: PanelId, view: ProgramView, notes: Vec<Note>, source: Option<PathBuf>) -> Self {
        let view = RwSignal::new_local(view);
        let program = Memo::new(move |_| view.with(|v| Shared::new(Arc::clone(&v.program))));
        let listing = Memo::new(move |_| view.with(|v| Shared::new(Arc::clone(&v.listing))));
        let references = Memo::new(move |_| view.with(|v| Shared::new(Arc::clone(&v.references))));
        let selection = Memo::new(move |_| view.with(|v| v.navigation.current.selection.clone()));
        let presentation = Memo::new(move |_| view.with(|v| v.navigation.current.presentation));
        let zoom = Memo::new(move |_| {
            view.with(|v| v.navigation.current.viewport.linear_scale.clamp(0.6, 3.0))
        });
        let zoom_gesture = RwSignal::new_local(None);
        let layout_zoom = zoom::layout_zoom(zoom, zoom_gesture);
        let anchor = RwSignal::new_local(None::<(u64, u64)>);
        let cursor = Memo::new(move |_| {
            anchor.get().map_or_else(
                || view.with(ProgramView::selected_address),
                |(_, head)| head,
            )
        });
        let model = Self {
            id,
            view,
            source: RwSignal::new_local(source),
            notes: RwSignal::new_local(Notes::new(notes)),
            anchor,
            scroll: RwSignal::new_local(Scroll::default()),
            left: RwSignal::new_local(0.0),
            left_pending: RwSignal::new_local(true),
            reveal_pending: RwSignal::new_local(false),
            geometry: RwSignal::new_local(Geometry::default()),
            window: RwSignal::new_local(None),
            hover: RwSignal::new_local(None),
            hover_timer: StoredValue::new_local(None),
            width: RwSignal::new_local(Width::default()),
            root: StoredValue::new_local(None),
            drag: StoredValue::new_local(None),
            expansion: Expansion::new(),
            program,
            listing,
            references,
            selection,
            presentation,
            zoom,
            layout_zoom,
            cursor,
            saved_signatures: RwSignal::new_local(Arc::default()),
            representation: RwSignal::new_local(Representation::Assembly),
            scroll_motion: crate::widgets::graph::motion::Tween::new(),
            scroll_target: StoredValue::new_local(None),
            inertia: crate::widgets::graph::motion::Inertia::new(),
            zoom_motion: crate::widgets::graph::motion::Tween::new(),
            zoom_target: StoredValue::new_local(None),
            zoom_gesture,
            zoom_settle: crate::widgets::graph::motion::Debounce::new(),
            timers: StoredValue::new_local(None),
            text: crate::panels::program::graph::TextSelection::new(),
            graph: crate::panels::program::graph::GraphState::new(),
            camera: RwSignal::new_local(crate::panels::program::graph::Camera::default()),
        };
        model.set_camera(crate::panels::program::graph::Camera::of(
            &model.view.get_untracked().navigation,
        ));
        model.restore_scroll();
        publish::start(model);
        pcode::start(model);
        signatures::start(model);
        width::start(model);
        model
    }

    /// Returns the view's current program without tracking.
    pub fn program_untracked(self) -> Arc<Program> {
        self.view.with_untracked(|v| Arc::clone(&v.program))
    }

    /// Returns the selected address without tracking.
    pub fn selected_address(self) -> u64 {
        self.view.with_untracked(ProgramView::selected_address)
    }

    /// Returns the image that the view shows without tracking.
    pub fn image(self) -> String {
        self.view.with_untracked(|v| v.program.image.clone())
    }

    /// Returns the height of a listing row at the current zoom and scale without tracking.
    pub fn row_height_untracked(self) -> f32 {
        shown_row_height(
            self.zoom.get_untracked(),
            self.layout_zoom.get_untracked(),
            self.geometry.get_untracked().scale,
        )
    }

    /// Returns the listing's viewport without tracking.
    pub fn viewport_untracked(self) -> Viewport {
        let geometry = self.geometry.get_untracked();
        Viewport {
            top: self.scroll.with_untracked(|s| s.top),
            rows: self.view.with_untracked(|v| v.listing.len()),
            height: geometry.height,
            row_height: self.row_height_untracked(),
        }
    }

    /// Returns the listing's viewport while tracking its signal reads.
    pub fn viewport(self) -> Viewport {
        let geometry = self.geometry.get();
        Viewport {
            top: self.scroll.with(|s| s.top),
            rows: self.listing.with(|l| l.len()),
            height: geometry.height,
            row_height: shown_row_height(self.zoom.get(), self.layout_zoom.get(), geometry.scale),
        }
    }

    /// Moves the top of the listing and stops any running scroll motion.
    ///
    /// The move also cancels a restore that still waits for its row.
    pub fn scroll_to(self, top: Position) {
        self.scroll_motion.stop();
        self.set_top(top);
    }

    /// Scrolls smoothly by `pixels` (matching a wheel step). Positive values scroll down.
    ///
    /// A step made while the view is scrolling continues from the target of the running scroll.
    pub fn scroll_smoothly(self, pixels: f32) {
        let Some(timers) = self.timers.get_value() else {
            return self.scroll_to(self.viewport_untracked().scrolled(pixels));
        };
        let viewport = self.viewport_untracked();
        let base = self
            .scroll_target
            .get_value()
            .filter(|_| self.scroll_motion.running())
            .unwrap_or(viewport.top);
        let target = Viewport {
            top: base,
            ..viewport
        }
        .scrolled(pixels);
        let from = viewport.top;
        let rows = viewport.rows;
        let distance = target.distance_from(from);
        self.scroll_target.set_value(Some(target));
        self.scroll_motion.run(
            &timers,
            crate::widgets::graph::motion::DURATION,
            move |p| {
                let top = if p >= 1.0 {
                    target
                } else {
                    from.advance(distance * p, rows)
                };
                self.set_top(top);
            },
        );
    }

    /// Continues moving the listing with `coast` after a touchpad gesture lifts.
    ///
    /// Vertical movement scrolls the rows here. Horizontal movement goes to `across`, which moves
    /// the listing sideways by the given pixels. Any other scroll stops the coast.
    pub fn coast(self, coast: Coast, across: impl Fn(f32) + 'static) {
        let Some(timers) = self.timers.get_value() else {
            return;
        };
        coast.run(self.scroll_motion, &timers, move |[dx, dy]| {
            if dy != 0.0 {
                self.set_top(self.viewport_untracked().scrolled(dy));
            }
            if dx != 0.0 {
                across(dx);
            }
        });
    }

    /// Moves the top of the listing and leaves a running scroll motion alone.
    fn set_top(self, top: Position) {
        if self.scroll.with_untracked(|s| s.top != top || s.pending()) {
            self.scroll.update(|s| s.set(top));
        }
    }

    /// Focuses the view if it is mounted.
    pub fn focus(self) {
        if let Some(root) = self.root.get_value() {
            root.focus();
        }
    }
}
