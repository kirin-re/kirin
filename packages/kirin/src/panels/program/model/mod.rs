//! The state of a program view.
//!
//! Everything the panel keeps between mounts lives here in signals. The model is created by
//! [`Panels::insert`](crate::state::panels::Panels::insert) under the panel's own reactive owner.

mod expansion;
mod navigation;
pub mod notes;
mod publish;
mod signatures;
pub mod width;
mod zoom;

use std::path::PathBuf;
use std::sync::Arc;

use crate::panels::program::graph::motion::Coast;
use crate::state::App;
use crate::state::hub::WindowKey;
use crate::state::reactive::Shared;
use kirin_app::navigation::{PanelId, Presentation};
use kirin_app::program_view::ProgramView;
use kirin_app::program_view::linear::Listing;
use kirin_app::references::Index as References;
use kirin_core::Selection;
use kirin_core::program::Program;
use zgui::prelude::*;
use zgui::view::TimeoutHandle;

pub use self::expansion::Expansion;
pub use self::navigation::Motion;
use self::notes::Notes;
pub use self::width::Width;
use crate::panels::program::linear::scroll::Scroll;
use crate::panels::program::linear::viewport::{Position, Viewport, shown_row_height};

/// Size of the listing and the scale of the window, as last measured by the view.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Geometry {
    /// Visible height of the listing in CSS pixels.
    pub height: f32,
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

/// A pending hover card: what it previews, and where.
#[derive(Clone, Debug, PartialEq)]
pub struct Hover {
    pub address: u64,
    pub references: bool,
    /// Where the card goes, in window CSS pixels.
    pub x: f32,
    pub y: f32,
    /// Area of the hovered text as x, y, width and height, used for links.
    ///
    /// Leaving this area hides the card. Buttons report when the pointer leaves them.
    pub area: Option<(f32, f32, f32, f32)>,
    /// True once the card is shown, after the hover delay.
    pub visible: bool,
    /// The pointer reached the card: leaving it closes the card.
    pub entered: bool,
}

#[derive(Copy, Clone)]
pub struct ProgramModel {
    pub app: App,
    pub id: PanelId,
    /// The program, its listing, references and navigation.
    pub view: RwSignal<ProgramView, LocalStorage>,
    /// The file the engine reads, once it is known. For a static-library member, this is the
    /// archive.
    pub source: RwSignal<Option<PathBuf>, LocalStorage>,
    pub notes: RwSignal<Notes, LocalStorage>,
    /// A keyboard or drag selection's fixed end and free end.
    pub anchor: RwSignal<Option<(u64, u64)>, LocalStorage>,
    pub scroll: RwSignal<Scroll, LocalStorage>,
    /// Horizontal scroll offset in CSS pixels.
    pub left: RwSignal<f32, LocalStorage>,
    /// The saved horizontal offset waits for the content width.
    pub left_pending: RwSignal<bool, LocalStorage>,
    /// Controls whether the cursor is brought into view once the listing is measured.
    ///
    /// It is set after a presentation change or a linked selection.
    pub reveal_pending: RwSignal<bool, LocalStorage>,
    pub geometry: RwSignal<Geometry, LocalStorage>,
    /// The main window the view is placed in.
    pub window: RwSignal<Option<WindowKey>, LocalStorage>,
    pub hover: RwSignal<Option<Hover>, LocalStorage>,
    /// The hover card's pending show or hide.
    pub hover_timer: StoredValue<Option<TimeoutHandle>, LocalStorage>,
    /// The content's extents, measured off the UI thread.
    pub width: RwSignal<Width, LocalStorage>,
    /// The view's root, while mounted: focusing the view focuses it.
    pub root: StoredValue<Option<NodeRef>, LocalStorage>,
    /// Where a row drag began (window CSS pixels), while the primary button is held.
    pub drag: StoredValue<Option<(f32, f32)>, LocalStorage>,
    pub expansion: Expansion,
    // Narrow views of `view`, compared by identity, so readers wake only for what changed.
    pub program: Memo<Shared<Program>>,
    pub listing: Memo<Shared<Listing>>,
    pub references: Memo<Shared<References>>,
    pub selection: Memo<Selection>,
    pub presentation: Memo<Presentation>,
    /// The listing's zoom as shown, 0.6 to 3.
    pub zoom: Memo<f32>,
    /// The zoom the listing's rows are laid out at, which the shown zoom scales.
    ///
    /// It holds while a zoom is in progress, as [`zoom`](mod@zoom) describes.
    pub layout_zoom: Memo<f32>,
    /// The cursor: the free end of the selection.
    pub cursor: Memo<u64>,
    /// Text selection in the listing, and the highlight of the clicked token.
    pub text: crate::panels::program::graph::TextSelection,
    /// The graph presentation's camera and layout.
    pub graph: crate::panels::program::graph::GraphState,
    /// The graph's camera as last reported, for history and the session.
    pub camera: RwSignal<crate::panels::program::graph::Camera, LocalStorage>,
    /// The listing's wheel steps and zoom ease toward their targets.
    pub scroll_motion: crate::panels::program::graph::motion::Tween,
    pub scroll_target: StoredValue<Option<Position>, LocalStorage>,
    /// Follows the listing's touchpad scrolling, which coasts on after the fingers lift.
    pub inertia: crate::panels::program::graph::motion::Inertia,
    pub zoom_motion: crate::panels::program::graph::motion::Tween,
    pub zoom_target: StoredValue<Option<f32>, LocalStorage>,
    /// The point a zoom in progress keeps still, from the listing's top left corner.
    pub zoom_gesture: RwSignal<Option<(f32, f32)>, LocalStorage>,
    /// Settles the zoom in progress once zoom input pauses.
    pub zoom_settle: crate::panels::program::graph::motion::Debounce,
    /// The mounted view's frame clock, which motions run on.
    pub timers: StoredValue<Option<Timers>, LocalStorage>,
    /// Saved prototypes for function headings, by start.
    pub saved_signatures: RwSignal<Arc<std::collections::BTreeMap<u64, String>>, LocalStorage>,
}

impl ProgramModel {
    /// Creates the model of a new program view showing `view`.
    ///
    /// Call it inside the panel's owner (`app.panels.insert(id, "program", ||
    /// ProgramModel::new(…))`).
    pub fn new(
        app: App,
        id: PanelId,
        view: ProgramView,
        notes: Vec<String>,
        source: Option<PathBuf>,
    ) -> Self {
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
            app,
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
            scroll_motion: crate::panels::program::graph::motion::Tween::new(),
            scroll_target: StoredValue::new_local(None),
            inertia: crate::panels::program::graph::motion::Inertia::new(),
            zoom_motion: crate::panels::program::graph::motion::Tween::new(),
            zoom_target: StoredValue::new_local(None),
            zoom_gesture,
            zoom_settle: crate::panels::program::graph::motion::Debounce::new(),
            timers: StoredValue::new_local(None),
            text: crate::panels::program::graph::TextSelection::new(),
            graph: crate::panels::program::graph::GraphState::new(),
            camera: RwSignal::new_local(crate::panels::program::graph::Camera::default()),
        };
        crate::panels::program::graph::host::set_camera(
            model,
            crate::panels::program::graph::host::camera_of(&model.view.get_untracked().navigation),
        );
        model.restore_scroll();
        publish::start(model);
        signatures::start(model);
        width::start(model);
        model
    }

    /// Returns the view's current program without tracking.
    pub fn program_untracked(self) -> Arc<Program> {
        self.view.with_untracked(|v| Arc::clone(&v.program))
    }

    /// Returns the address at which the selection is located, without tracking.
    pub fn selected_address(self) -> u64 {
        self.view.with_untracked(ProgramView::selected_address)
    }

    /// Returns the image the view shows, without tracking.
    pub fn image(self) -> String {
        self.view.with_untracked(|v| v.program.image.clone())
    }

    /// Returns the height of a listing row as shown at the current zoom and scale, without tracking.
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

    /// Returns the listing's viewport. This read is tracked.
    pub fn viewport(self) -> Viewport {
        let geometry = self.geometry.get();
        Viewport {
            top: self.scroll.with(|s| s.top),
            rows: self.listing.with(|l| l.len()),
            height: geometry.height,
            row_height: shown_row_height(self.zoom.get(), self.layout_zoom.get(), geometry.scale),
        }
    }

    /// Moves the top of the listing. Scrolling by the user cancels any restore that is still
    /// waiting.
    pub fn scroll_to(self, top: Position) {
        self.scroll_motion.stop();
        self.set_top(top);
    }

    /// Scrolls smoothly by `pixels`, the way a wheel step does. Positive values scroll down.
    ///
    /// Further steps that arrive while scrolling continue from where the running scroll was
    /// heading.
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
            crate::panels::program::graph::motion::DURATION,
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

    /// Carries the listing on with `coast` after a touchpad gesture lifts.
    ///
    /// The rows move here, and `across` moves the listing sideways by the pixels it is given. Any
    /// other scroll stops the coast.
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

    /// Moves the listing's top, leaving a running scroll motion alone.
    fn set_top(self, top: Position) {
        if self.scroll.with_untracked(|s| s.top != top || s.pending()) {
            self.scroll.update(|s| s.set(top));
        }
    }

    /// Focuses the view, when it is mounted.
    pub fn focus(self) {
        if let Some(root) = self.root.get_value() {
            root.focus();
        }
    }
}
