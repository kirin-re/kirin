//! Dock panel that shows the disassembly listing of a program and follows its cursor,
//! selection and navigation.

pub(crate) mod classification;
pub(crate) mod decode;
pub(crate) mod hover;
pub(crate) mod linear_minimap;
pub(crate) mod scroll;

mod arrows;
mod context_menu;
mod expansion;
mod graph_view;
mod linear_layout;
mod listing_selection;
mod raw_row;
mod signatures;
mod sticky;

use crate::panel_hub;
use gpui_kit::component::{
    ActiveTheme, Disableable, IconName, Sizable,
    button::{Button, ButtonVariants},
    dock::{BasePanel, Panel, PanelEvent, PanelInfo, PanelState},
    menu::ContextMenuExt,
    popover::Popover,
    scroll::ScrollableElement,
    tab::{Tab, TabBar},
    tooltip::Tooltip,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use kirin_app::context::ProgramContext;
use kirin_app::navigation::{Navigation, Presentation};
use kirin_app::program_view::ProgramView;
use kirin_core::program::Row;

const BYTE_PREVIEW_BYTES: u64 = 6;
const BYTE_PREVIEW_WIDTH: f32 = 140.;

actions!(
    program,
    [
        ZoomIn,
        ZoomOut,
        ResetZoom,
        CopySelection,
        FollowEdge,
        /// Collapses a range selection to its cursor, or goes back in history if there is no range selection.
        Escape,
    ]
);

//
// MARK: Actions
//
/// Moves the listing cursor.
///
/// Bindings with `extend` set move the free end of the selection instead. The handler reads
/// the live Shift state rather than this field (see `ProgramPanel::move_cursor`).
#[derive(Action, Clone, PartialEq, serde::Deserialize)]
#[action(namespace = program, no_json)]
pub struct MoveCursor {
    motion: Motion,
    extend: bool,
}
#[derive(Clone, Copy, PartialEq, serde::Deserialize)]
enum Motion {
    Left,
    Right,
    Up,
    Down,
    RowStart,
    RowEnd,
    RegionStart,
    RegionEnd,
    PageUp,
    PageDown,
}

/// Installs the listing keys and the command handlers of the view.
pub fn init(cx: &mut App) {
    let context = Some("Program && !ProgramControls");

    for (keys, extended, motion) in [
        ("left", "shift-left", Motion::Left),
        ("right", "shift-right", Motion::Right),
        ("up", "shift-up", Motion::Up),
        ("down", "shift-down", Motion::Down),
        ("home", "shift-home", Motion::RowStart),
        ("end", "shift-end", Motion::RowEnd),
        ("ctrl-home", "shift-ctrl-home", Motion::RegionStart),
        ("ctrl-end", "shift-ctrl-end", Motion::RegionEnd),
        ("pageup", "shift-pageup", Motion::PageUp),
        ("pagedown", "shift-pagedown", Motion::PageDown),
    ] {
        cx.bind_keys([
            KeyBinding::new(
                keys,
                MoveCursor {
                    motion,
                    extend: false,
                },
                context,
            ),
            KeyBinding::new(
                extended,
                MoveCursor {
                    motion,
                    extend: true,
                },
                context,
            ),
        ]);
    }
    let view = "Program && !ProgramControls && !Input";
    let keys = [
        crate::keybindings::fixed("secondary-+", ZoomIn, Some(view), cx),
        crate::keybindings::fixed("secondary-=", ZoomIn, Some(view), cx),
        crate::keybindings::fixed("secondary--", ZoomOut, Some(view), cx),
        crate::keybindings::fixed("secondary-0", ResetZoom, Some(view), cx),
        crate::keybindings::fixed(
            "secondary-c",
            CopySelection,
            Some("Program && !ProgramControls"),
            cx,
        ),
        crate::keybindings::fixed(
            "secondary-enter",
            FollowEdge,
            Some("Program && !ProgramControls"),
            cx,
        ),
    ];
    cx.bind_keys(keys);
    cx.bind_keys([KeyBinding::new(
        "escape",
        Escape,
        Some("Program && !ProgramControls && !Input"),
    )]);
}

/// Main listing or graph panel for a program view.
pub struct ProgramPanel {
    id: u64,

    /// Identifier (`workspaces::id`) of the main window showing the view.
    ///
    /// The value is `None` until the dock places the view. The view registers its context in
    /// that window.
    window: Option<u64>,

    /// Saved signatures formatted for function headings, cached by project revision.
    saved_signatures: signatures::Cache,
    expansion: expansion::State,
    classification_projection_running: bool,
    selection_anchor: Option<(u64, u64)>,
    row_drag: Option<Point<Pixels>>,

    /// Position where a left-button drag over graph rows began.
    graph_row_drag: Option<Point<Pixels>>,

    /// Touchpad pinch in progress, shared by the linear and graph presentations.
    pinch: crate::widgets::pinch::Pinch,
    row_drag_task: Option<Task<()>>,
    hover_preview: Option<hover::Hover>,
    linear_bounds: Bounds<Pixels>,
    notes: Vec<String>,
    decode_notes_source: Option<std::sync::Weak<Vec<String>>>,
    note_index: std::collections::HashSet<String>,
    notes_list: ListState,
    source: Option<std::path::PathBuf>,
    pub(crate) view: ProgramView,
    scroll: scroll::Scroll,
    minimap_bounds: Bounds<Pixels>,
    minimap_drag: Option<f32>,
    minimap_selection: Option<(u64, u64)>,
    listing_selection_key: Option<(String, u64, Option<u64>, bool)>,
    graph_selection: listing_selection::ListingSelection,
    listing_selection: listing_selection::ListingSelection,
    linear_reveal_pending: bool,
    linear_left_pending: std::cell::Cell<bool>,

    /// Device pixels per logical pixel in the window, as of the last render.
    ///
    /// Rows are laid out on whole device pixels, so the row height depends on this value.
    device_scale: f32,
    linear_width_hint: kirin_app::program_view::linear::WidthHint,
    linear_width_cache: linear_layout::WidthCache,
    pub(crate) focus: FocusHandle,

    /// Subscription that makes the view the active program of its window when it takes focus.
    ///
    /// Keys pressed in the view then act on it.
    focus_in: Option<Subscription>,
    graph: Option<std::sync::Arc<kirin_app::program_view::graph::Graph>>,
    graph_key: Option<graph_view::GraphKey>,
    graph_fit_pending: bool,
    graph_task: Option<Task<()>>,
    graph_camera_pending: Option<graph_view::CameraAction>,
    graph_bounds: Bounds<Pixels>,
    graph_drag: Option<Point<Pixels>>,
    graph_overview: graph_view::Overview,
}
impl ProgramPanel {
    /// Creates a panel for `view` with the decode `notes`.
    pub fn from_view(view: ProgramView, notes: Vec<String>, cx: &mut Context<Self>) -> Self {
        cx.observe(&crate::windows::preferences::state(cx), |_, _, cx| {
            cx.notify()
        })
        .detach();
        cx.observe(&panel_hub::hub(cx), |_, _, cx| cx.notify())
            .detach();
        let panel = Self {
            id: kirin_app::identity::allocate(),
            window: None,
            saved_signatures: Default::default(),
            expansion: Default::default(),
            classification_projection_running: false,
            selection_anchor: None,
            row_drag: None,
            focus_in: None,
            graph_row_drag: None,
            pinch: Default::default(),
            row_drag_task: None,
            hover_preview: None,
            linear_bounds: Bounds::default(),
            notes_list: ListState::new(notes.len(), ListAlignment::Top, px(320.)),
            note_index: notes.iter().cloned().collect(),
            notes,
            decode_notes_source: None,
            source: None,
            view,
            scroll: scroll::Scroll::new(),
            minimap_bounds: Bounds::default(),
            minimap_drag: None,
            minimap_selection: None,
            listing_selection_key: None,
            graph_selection: Default::default(),
            listing_selection: Default::default(),
            linear_reveal_pending: false,
            linear_left_pending: std::cell::Cell::new(true),
            device_scale: 1.,
            linear_width_hint: Default::default(),
            linear_width_cache: Default::default(),
            focus: cx.focus_handle(),
            graph: None,
            graph_key: None,
            graph_fit_pending: false,
            graph_task: None,
            graph_camera_pending: None,
            graph_bounds: Bounds::default(),
            graph_drag: None,
            graph_overview: Default::default(),
        };
        panel.restore_scroll();
        panel
    }

    /// Sets the source file that the view was opened from.
    pub fn set_source(&mut self, source: std::path::PathBuf) {
        self.source = Some(source);
    }

    /// Returns the state needed to open a duplicate panel.
    pub fn prepare_duplicate(&self) -> (ProgramView, Vec<String>, Option<std::path::PathBuf>) {
        let mut view = self.view.clone();
        view.navigation = self.snapshot();
        (view, self.notes.clone(), self.source.clone())
    }

    fn record_decode_notes(&mut self, notes: Vec<String>) {
        let previous = self.notes.len();

        for note in notes {
            if self.note_index.insert(note.clone()) {
                self.notes.push(note);
            }
        }
        if self.notes.len() != previous {
            self.notes_list
                .splice(previous..previous, self.notes.len() - previous);
        }
    }

    fn record_decode_error(&mut self, address: u64, error: String, cx: &mut Context<Self>) {
        self.record_decode_notes(vec![format!("Decoding at 0x{address:x} failed: {error}")]);
        cx.notify();
    }

    /// Returns the source file that the view was opened from.
    pub fn source(&self) -> Option<&std::path::PathBuf> {
        self.source.as_ref()
    }

    /// Rebuilds a saved program view from its session state.
    ///
    /// Reopens the project of the view unless another view already did, and restores the
    /// cached analysis.
    ///
    /// # Errors
    ///
    /// Returns a user-facing message if the state names no program, the project was never
    /// saved or no longer holds the program, or the cached analysis cannot be restored.
    pub fn prepare_restore(
        value: &serde_json::Value,
        window: u64,
        cx: &mut App,
    ) -> Result<(ProgramView, Vec<String>, Option<std::path::PathBuf>), String> {
        let (program, notes, source) = match value["image"].as_str() {
            Some(image) => {
                let file = value["project"]
                    .as_str()
                    .filter(|file| !file.is_empty())
                    .map(std::path::PathBuf::from)
                    .ok_or("This program's project was never saved. Import the binary again.")?;
                let open = panel_hub::hub(cx)
                    .read(cx)
                    .knowledge
                    .get(image)
                    .filter(|project| project.file.as_ref() == Some(&file))
                    .and_then(|project| project.sources.get(image).cloned());
                let (source, installed) = match open {
                    Some(source) => (source, false),
                    None => {
                        let opened = kirin_app::project::open(&file)?;
                        let Some(source) = opened
                            .programs
                            .iter()
                            .find(|program| program.image == image)
                            .map(|program| program.source.clone())
                        else {
                            kirin_app::project::discard(&opened.knowledge);
                            return Err(format!(
                                "{} no longer holds this program.",
                                file.display()
                            ));
                        };
                        let name = file
                            .file_stem()
                            .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
                        crate::project::knowledge::install(
                            opened.programs,
                            name,
                            opened.knowledge,
                            Some(file.clone()),
                            window,
                            cx,
                        );
                        (source, true)
                    }
                };

                match kirin_app::analysis::open::restore_from(image, &source) {
                    Ok(opened) => (opened.program, opened.notes, Some(source)),
                    Err(error) => {
                        if installed {
                            crate::project::knowledge::close(image, cx);
                        }
                        return Err(format!(
                            "{error} Open {} again with File → Open project….",
                            file.display()
                        ));
                    }
                }
            }
            None => return Err("Import a binary to create a program view.".into()),
        };
        let mut view = ProgramView::new(program).map_err(str::to_owned)?;

        if let Ok(navigation) = serde_json::from_value::<Navigation>(value["navigation"].clone())
            && navigation.current.location.image == view.program.image
        {
            view.navigation = navigation;
        }
        Ok((view, notes, source))
    }

    /// Rebuilds a saved panel from its session state and `view`.
    pub fn restore(
        value: &serde_json::Value,
        view: ProgramView,
        notes: Vec<String>,
        source: Option<std::path::PathBuf>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut panel = Self::from_view(view, notes, cx);
        if let Some(id) = value["id"].as_u64().filter(|id| *id != 0) {
            panel.id = id;
            kirin_app::identity::reserve(id);
        }
        panel.source = source;
        panel.restore_scroll();
        panel
    }

    fn publish(&self, active: bool, cx: &mut Context<Self>) {
        self.publish_context(active, active, cx);
    }

    fn publish_context(&self, active: bool, claim_selection: bool, cx: &mut Context<Self>) {
        // Wait until the view is placed in a window before registering.
        let Some(window) = self.window else {
            return;
        };
        let hub = panel_hub::hub(cx);
        let weak = cx.entity().downgrade();
        hub.update(cx, |hub, cx| {
            let selection = self.view.navigation.current.selection.clone();
            let changed = hub.contexts.get(&self.id).is_none_or(|context| {
                context.selection != selection
                    || context.program.revision != self.view.program.revision
            });
            let newly_active = active && hub.sources.last_active.get(&window) != Some(&self.id);
            let owner_changed =
                claim_selection && hub.selection_owners.insert(self.id, self.id) != Some(self.id);
            hub.sources.programs.insert(self.id, window);
            hub.views.insert(self.id, weak);
            hub.contexts.insert(
                self.id,
                ProgramContext {
                    references: self.view.references.clone(),
                    source: self.id,
                    program: self.view.program.clone(),
                    selection,
                },
            );

            if active || !hub.sources.last_active.contains_key(&window) {
                hub.sources.activate_program(self.id);
            }
            if changed || newly_active || owner_changed {
                cx.notify();
            }
        });
        crate::project::knowledge::ensure(
            self.view.program.clone(),
            self.source.clone(),
            window,
            cx,
        );
    }

    //
    // MARK: Zoom
    //
    fn linear_scale(&self) -> f32 {
        self.view
            .navigation
            .current
            .viewport
            .linear_scale
            .clamp(0.6, 3.)
    }

    fn linear_row_height(&self) -> f32 {
        // `uniform_list` lays out rows on whole device pixels. The requested height and the
        // pixel-to-row conversions must agree, because fractional error accumulates into many
        // rows deep in a zoomed listing.
        linear_row_height_for_scale(self.linear_scale(), self.device_scale)
    }

    /// Follows a change of the window scale factor, keeping the same row at the top.
    ///
    /// The scale factor changes when the window moves to another monitor or a display
    /// setting changes.
    fn track_device_scale(&mut self, device_scale: f32) {
        if !(device_scale.is_finite() && device_scale > 0.) || device_scale == self.device_scale {
            return;
        }

        // The scroll adapter reads the old geometry before applying the new
        // row height during render, preserving the integer row and fraction.
        self.device_scale = device_scale;
    }

    fn zoom(&mut self, zoom_in: bool, cx: &mut Context<Self>) {
        self.zoom_by(if zoom_in { Some(1.2) } else { Some(1. / 1.2) }, None, cx);
    }

    /// Scales the current presentation by `factor`, or resets it to 100% for `None`.
    ///
    /// The linear listing keeps a single point still. In order of preference:
    ///
    /// - `anchor`, measured from the top left of the list (the pointer for Ctrl+wheel).
    /// - The cursor row at the left edge, if it is visible.
    /// - The top left of the view.
    fn zoom_by(&mut self, factor: Option<f32>, anchor: Option<Point<f32>>, cx: &mut Context<Self>) {
        if self.view.navigation.current.presentation == Presentation::Graph {
            let viewport = &mut self.view.navigation.current.viewport;
            viewport.graph_scale =
                factor.map_or(1., |factor| (viewport.graph_scale * factor).clamp(0.15, 3.));
            self.graph_changed(cx);
            return;
        }
        let old_height = f64::from(self.linear_row_height());
        let old_scale = self.linear_scale();
        let scale = factor.map_or(1., |factor| (old_scale * factor).clamp(0.6, 3.));

        if scale == old_scale {
            return;
        }
        let offset = self.scroll.0.borrow().base_handle.offset();
        let top = self.scroll.position();
        let view_height = f64::from(self.linear_bounds.size.height);
        let anchor_x = anchor.map_or(0., |anchor| anchor.x.max(0.));
        let anchor = anchor.map(|anchor| f64::from(anchor.y)).unwrap_or_else(|| {
            self.view
                .listing
                .row_for_address(self.view.selected_address())
                .map(|row| {
                    kirin_app::program_view::linear::scroll::Position::at(row).distance_from(top)
                        * old_height
                })
                .filter(|y| *y >= 0. && *y + old_height <= view_height)
                .unwrap_or(0.)
        });
        self.view.navigation.current.viewport.linear_scale = scale;
        let new_height = f64::from(self.linear_row_height());
        let new_top = top.advance(
            anchor / old_height - anchor / new_height,
            self.view.listing.len(),
        );
        self.scroll.set_position(new_top);

        // Content widths scale with the zoom. Keep the column under the pointer, or the left
        // edge, where it was.
        let old_left = f32::from(-offset.x).max(0.);
        let left = -((old_left + anchor_x) * scale / old_scale - anchor_x).max(0.);
        self.scroll
            .0
            .borrow()
            .base_handle
            .set_offset(point(px(left), offset.y));
        panel_hub::notify_session(cx);
        cx.notify();
    }

    fn snapshot(&self) -> Navigation {
        let mut navigation = self.view.navigation.clone();
        if navigation.current.presentation == Presentation::Linear {
            let state = self.scroll.0.borrow();
            if !self.linear_left_pending.get() {
                navigation.current.viewport.linear_left =
                    f32::from(-state.base_handle.offset().x).max(0.);
            }
            if !self.scroll.pending() {
                let top = self
                    .scroll
                    .position()
                    .row()
                    .min(self.view.listing.len().saturating_sub(1));
                if let Some(row) = self.view.listing.row(top) {
                    navigation.scroll_linear(row.address());
                }
            }
        }
        navigation
    }
    pub(crate) fn history(&mut self, back: bool, cx: &mut Context<Self>) {
        self.selection_anchor = None;
        self.view.navigation = self.snapshot();
        let changed = if back {
            self.view.navigation.back()
        } else {
            self.view.navigation.forward()
        };
        if changed {
            self.graph_camera_pending = None;
            self.graph_fit_pending = false;
            self.restore_scroll();
            self.publish(true, cx);
            cx.emit(PanelEvent::LayoutChanged);
            panel_hub::notify_session(cx);
            cx.notify();
        }
    }

    //
    // MARK: Cursor
    //
    /// Moves the cursor by `action`, extending the selection if `extend` is true.
    ///
    /// `extend` comes from the live Shift state, not the binding. A held arrow key repeats its
    /// original keystroke, so pressing or releasing Shift mid-repeat must still start or stop
    /// extending.
    fn move_cursor(&mut self, action: &MoveCursor, extend: bool, cx: &mut Context<Self>) {
        use kirin_app::program_view::cursor::{Move, moved};
        let selected = self.selected_address();
        let (anchor, head) = self.selection_anchor.unwrap_or((selected, selected));
        let page = ((f32::from(self.linear_bounds.size.height) / self.linear_row_height()).floor()
            as u64)
            .saturating_sub(1)
            .max(1);
        let motion = match action.motion {
            Motion::Left => Move::Left,
            Motion::Right => Move::Right,
            Motion::Up => Move::Up,
            Motion::Down => Move::Down,
            Motion::RowStart => Move::RowStart,
            Motion::RowEnd => Move::RowEnd,
            Motion::RegionStart => Move::RegionStart,
            Motion::RegionEnd => Move::RegionEnd,
            Motion::PageUp => Move::PageUp(page),
            Motion::PageDown => Move::PageDown(page),
        };

        // Right on collapsed padding or a collapsed array expands it, like a tree row.
        if motion == Move::Right && !extend {
            if self
                .view
                .listing
                .padding_at(head)
                .is_some_and(|(_, expanded)| !expanded)
            {
                self.toggle_padding(head, cx);
                return;
            }
            if self
                .view
                .listing
                .array_at(head)
                .is_some_and(|(_, expanded)| !expanded)
            {
                self.toggle_array(head, cx);
                return;
            }
        }
        let Some(to) = moved(&self.view.listing, &self.view.program, head, motion) else {
            return;
        };

        if extend {
            self.selection_anchor = Some((anchor, head));
            self.extend_selection(to, cx);
        } else {
            self.select_address(to, cx);
        }
        if self.view.navigation.current.presentation == Presentation::Graph {
            self.reveal_graph_selection(cx);
        } else if let Some(row) = self.view.listing.row_for_address(to) {
            // The sticky heading covers the top row. A cursor moving there scrolls the listing
            // so the cursor lands just below the heading.
            let top = self.scroll.position();
            let under_heading =
                kirin_app::program_view::linear::scroll::Position::at(row).distance_from(top) < 1.
                    && kirin_app::program_view::sticky::heading(
                        &self.view.program,
                        &self.view.listing,
                        row,
                    )
                    .is_some_and(|(heading, _)| heading < row);
            if under_heading {
                self.scroll
                    .scroll_to_item_strict(row as usize - 1, ScrollStrategy::Top);
            } else {
                self.scroll
                    .scroll_to_item(row as usize, ScrollStrategy::Nearest);
            }
        }
        cx.notify();
    }

    fn begin_row_drag(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.row_drag = Some(position);
        self.row_drag_task = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(50))
                    .await;
                let running = this.update_in(cx, |this, window, cx| {
                    if this.row_drag.is_none() || !this.focus.is_focused(window) {
                        return false;
                    }
                    let bounds = this.linear_bounds;
                    let pointer = window.mouse_position();

                    if this
                        .row_drag
                        .is_some_and(|start| (pointer.y - start.y).abs() <= px(3.))
                        || bounds.size.height <= px(0.)
                        || pointer.x < bounds.left()
                        || pointer.x > bounds.right()
                    {
                        return true;
                    }
                    let direction = if pointer.y < bounds.top() + px(24.) {
                        -1
                    } else if pointer.y > bounds.bottom() - px(24.) {
                        1
                    } else {
                        return true;
                    };
                    let (top, next, edge) = linear_drag_rows(
                        f32::from(-this.scroll.0.borrow().base_handle.offset().y),
                        this.linear_row_height(),
                        f32::from(bounds.size.height),
                        this.view.listing.len().saturating_sub(this.scroll.origin()),
                        direction < 0,
                    );
                    let origin = this.scroll.origin();
                    let (top, next, edge) = (top + origin, next + origin, edge + origin);

                    if let Some(row) = this.view.listing.row(edge)
                        && !matches!(
                            row,
                            Row::Function { .. }
                                | Row::Unmapped { .. }
                                | Row::Gap { .. }
                                | Row::Region { .. }
                        )
                    {
                        let address = match row {
                            Row::Undefined { end, .. } | Row::Padding { end, .. }
                                if direction > 0 =>
                            {
                                end - 1
                            }
                            row => row.address(),
                        };

                        if this
                            .selection_anchor
                            .is_none_or(|(_, head)| head != address)
                        {
                            this.extend_selection(address, cx);
                        }
                        if next != top
                            && this
                                .selection_anchor
                                .is_some_and(|(_, head)| head == address)
                        {
                            this.scroll
                                .scroll_to_item_strict(next as usize, ScrollStrategy::Top);
                            cx.notify();
                        }
                    } else if next != top {
                        this.scroll
                            .scroll_to_item_strict(next as usize, ScrollStrategy::Top);
                        cx.notify();
                    }
                    true
                });

                if !matches!(running, Ok(true)) {
                    break;
                }
            }
        }));
    }

    //
    // MARK: Selection
    //
    fn select_block(&mut self, address: u64, cx: &mut Context<Self>) {
        self.cancel_scroll_restore();
        if self.view.select_block(address).is_ok() {
            self.selection_anchor = Some((address, address));
            self.publish(true, cx);
            cx.notify();
        }
    }
    pub(crate) fn select_function(&mut self, address: u64, cx: &mut Context<Self>) {
        if let Some(function) = self
            .view
            .program
            .functions
            .iter()
            .find(|f| f.start == address)
        {
            self.select_span(function.start..function.end, cx);
        }
    }

    /// Selects all bytes covered by a heading or padding row.
    fn select_span(&mut self, range: std::ops::Range<u64>, cx: &mut Context<Self>) {
        self.cancel_scroll_restore();
        let start = range.start;
        if self.view.select_range(range).is_ok() {
            self.selection_anchor = Some((start, start));
            self.publish(true, cx);
            cx.notify();
        }
    }

    /// Expands or collapses the array containing `address`.
    fn toggle_array(&mut self, address: u64, cx: &mut Context<Self>) {
        self.toggle_expansion(true, address, cx);
    }

    /// Expands or collapses the padding run containing `address`.
    fn toggle_padding(&mut self, address: u64, cx: &mut Context<Self>) {
        self.toggle_expansion(false, address, cx);
    }

    fn extend_selection(&mut self, address: u64, cx: &mut Context<Self>) {
        self.cancel_scroll_restore();
        let anchor = self
            .selection_anchor
            .map_or(self.view.selected_address(), |(anchor, _)| anchor);
        let range = kirin_app::program_view::cursor::span(&self.view.program, anchor, address);
        if self.view.select_range(range).is_ok() {
            self.selection_anchor = Some((anchor, address));
            self.publish(true, cx);
            panel_hub::notify_session(cx);
            cx.notify();
        }
    }

    //
    // MARK: Scrolling
    //
    fn cancel_scroll_restore(&mut self) {
        if self.scroll.cancel_restore() {
            self.view.navigation = self.snapshot();
        }
    }

    fn restore_scroll(&self) {
        self.linear_left_pending.set(true);
        if let Some(row) = self
            .view
            .listing
            .row_for_address(self.view.navigation.current.viewport.linear_top)
        {
            let row = kirin_app::program_view::sticky::restored_top(
                &self.view.program,
                &self.view.listing,
                row,
            );
            self.scroll
                .scroll_to_item_strict(row as usize, ScrollStrategy::Top);
        } else {
            self.scroll.wait_for_row();
        }
    }

    /// Scrolls the navigation target to the top of the listing.
    ///
    /// - If the target starts a region, the region heading goes to the top instead.
    /// - If the sticky function heading would cover the target, the row above it goes to the
    ///   top, so the target lands just below the heading.
    ///
    /// Saved viewports use `restore_scroll`, which keeps their exact top row.
    fn reveal_top(&self) {
        let address = self.view.navigation.current.viewport.linear_top;
        let Some(row) = self.view.listing.row_for_address(address) else {
            self.scroll.wait_for_row();
            return;
        };
        if let Some(heading) = self.view.listing.region_heading(address) {
            self.linear_left_pending.set(true);
            self.scroll
                .scroll_to_item_strict(heading as usize, ScrollStrategy::Top);
            return;
        }
        let covered =
            kirin_app::program_view::sticky::heading(&self.view.program, &self.view.listing, row)
                .is_some_and(|(heading, _)| heading < row);
        self.linear_left_pending.set(true);
        self.scroll.scroll_to_item_strict(
            row.saturating_sub(covered as u64) as usize,
            ScrollStrategy::Top,
        );
    }

    fn restore_horizontal(&self) {
        let left = self.view.navigation.current.viewport.linear_left;
        let left = if left.is_finite() { left.max(0.) } else { 0. };
        let handle = &self.scroll.0.borrow().base_handle;
        handle.set_offset(point(px(-left), handle.offset().y));
        self.linear_left_pending.set(false);
    }
    pub(crate) fn jump(&mut self, jump: kirin_app::program_view::Jump, cx: &mut Context<Self>) {
        if let Ok(destination) = self.view.destination(jump) {
            self.navigate(destination, cx);
        }
    }

    /// Moves the view to `address` and shows it.
    pub fn navigate(&mut self, address: u64, cx: &mut Context<Self>) {
        self.selection_anchor = None;
        self.view.navigation = self.snapshot();
        if self.view.navigate(address).is_err() {
            return;
        }
        self.reveal_top();
        if self.view.navigation.current.presentation == Presentation::Graph {
            self.center_graph(cx);
        }
        self.publish(true, cx);
        cx.emit(PanelEvent::LayoutChanged);
        panel_hub::notify_session(cx);
        cx.notify();
    }

    /// Returns a mouse-up handler that gives focus back to the view after a toolbar click.
    ///
    /// The click leaves focus on the toolbar control. Taking it back keeps the view keys
    /// working, along with the shortcut hints in menus, which follow focus. A popover that the
    /// click opened keeps its focus.
    fn refocus_after_click(
        &self,
        cx: &mut Context<Self>,
    ) -> impl Fn(&MouseUpEvent, &mut Window, &mut App) + 'static {
        let focus = self.focus.clone();
        let entity = cx.entity().downgrade();
        move |_, window, cx| {
            let focus = focus.clone();
            let entity = entity.clone();
            window.defer(cx, move |window, cx| {
                if entity.upgrade().is_none() {
                    return;
                }
                let stack = window.context_stack();
                let on_control = stack.iter().any(|c| c.contains("ProgramControls"));
                let in_popup = stack
                    .iter()
                    .any(|c| c.contains("PopupMenu") || c.contains("Popover"));
                if on_control && !in_popup {
                    focus.focus(window, cx);
                }
            });
        }
    }
    pub(crate) fn change_presentation(&mut self, mode: Presentation, cx: &mut Context<Self>) {
        if self.view.navigation.current.presentation == mode {
            return;
        }
        if mode == Presentation::Linear {
            self.linear_reveal_pending = true;
            self.view.navigation.current.presentation = mode;
            self.restore_scroll();
        } else {
            self.view.navigation = self.snapshot();

            if self.view.set_presentation(mode).is_err() {
                return;
            }
            let function = self
                .view
                .program
                .function_at(self.selected_address())
                .map(|f| f.start);
            self.graph_fit_pending =
                self.view.navigation.current.viewport.graph_function != function;
            if !self.graph_fit_pending
                && let Some(graph) = self.ensure_graph(cx)
                && let Some(node) = graph.node_at(self.selected_address())
            {
                let viewport = &self.view.navigation.current.viewport;
                let center = node.center();
                let visible = (center[0] - viewport.graph_center[0]).abs() * viewport.graph_scale
                    < f32::from(self.graph_bounds.size.width) / 2.
                    && (center[1] - viewport.graph_center[1]).abs() * viewport.graph_scale
                        < f32::from(self.graph_bounds.size.height) / 2.;
                if !visible {
                    self.center_graph(cx);
                }
            }
        }
        cx.emit(PanelEvent::LayoutChanged);
        panel_hub::notify_session(cx);
        cx.notify();
    }
    pub(crate) fn follow_at(&mut self, address: u64, _window: &mut Window, cx: &mut Context<Self>) {
        let targets = self.view.references.targets(&self.view.program, address);
        if targets.len() == 1 {
            self.navigate(targets[0].target, cx);
        } else if !targets.is_empty() {
            let context = self.context_at(address, cx);
            crate::windows::references::open(context, cx.entity().downgrade(), true, cx);
        }
    }
    pub(crate) fn show_references(
        &mut self,
        address: u64,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let context = self.context_at(address, cx);
        crate::windows::references::open(context, cx.entity().downgrade(), false, cx);
    }
    pub(crate) fn context_at(&mut self, address: u64, cx: &mut Context<Self>) -> ProgramContext {
        if !self.view.selection_contains(address) {
            self.select_address(address, cx);
        }
        ProgramContext {
            references: self.view.references.clone(),
            source: self.id,
            program: self.view.program.clone(),
            selection: self.view.navigation.current.selection.clone(),
        }
    }

    fn select_address(&mut self, address: u64, cx: &mut Context<Self>) {
        self.cancel_scroll_restore();
        self.selection_anchor = None;
        if self.view.select(address).is_err() {
            return;
        }
        self.publish(true, cx);
        cx.emit(PanelEvent::LayoutChanged);
        panel_hub::notify_session(cx);
        cx.notify();
    }

    /// Applies a selection published by a linked editor.
    ///
    /// The selection is applied without changing focus or navigation history.
    pub(crate) fn sync_selection(
        &mut self,
        selection: kirin_core::Selection,
        owner: u64,
        cx: &mut Context<Self>,
    ) {
        let result = self.view.select_selection(selection);

        if result.is_err() {
            return;
        }
        self.selection_anchor = None;
        self.row_drag = None;
        self.listing_selection = Default::default();
        self.graph_selection = Default::default();
        panel_hub::hub(cx).update(cx, |hub, cx| {
            hub.selection_owners.insert(self.id, owner);
            cx.notify();
        });
        self.linear_reveal_pending = true;

        if self.view.navigation.current.presentation == Presentation::Graph {
            self.center_graph(cx);
        }
        self.publish(false, cx);
        panel_hub::notify_session(cx);
        cx.notify();
    }

    fn selected_address(&self) -> u64 {
        self.view.selected_address()
    }
}

//
// MARK: Panel traits
//
impl Focusable for ProgramPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}
impl EventEmitter<PanelEvent> for ProgramPanel {}
impl BasePanel for ProgramPanel {
    fn closable(&self, _: &App) -> bool {
        true
    }

    fn on_added_to(
        &mut self,
        _: WeakEntity<gpui_kit::component::dock::TabGroup>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.window = Some(crate::workspace::workspaces::id(window));
        self.publish(false, cx);
        self.focus_in = Some(cx.on_focus_in(&self.focus.clone(), window, |this, _, cx| {
            this.publish(true, cx)
        }));
    }

    fn set_active(&mut self, active: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.window = Some(crate::workspace::workspaces::id(window));
        self.publish_context(active, false, cx);
    }

    fn on_removed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The panel is moving to another window, not closing.
        if crate::workspace::detached::moving() {
            return;
        }
        let id = self.id;
        panel_hub::hub(cx).update(cx, |hub, cx| {
            hub.sources.close(id);
            hub.views.remove(&id);
            hub.selection_owners.remove(&id);
            hub.contexts.remove(&id);
            cx.notify();
        });
        decode::cancel_unused(&self.view.program.image, cx);
        crate::workspace::project_files::view_removed(
            self.view.program.image.clone(),
            cx.entity(),
            window,
            cx,
        );
    }

    fn panel_name(&self) -> &'static str {
        "kirin.program"
    }

    fn dump(&self, cx: &App) -> PanelState {
        let mut state = PanelState::new("kirin.program");

        // Only a saved project can be reopened in a later session.
        let project = panel_hub::hub(cx)
            .read(cx)
            .knowledge
            .get(&self.view.program.image)
            .and_then(|project| project.file.clone());
        state.info = PanelInfo::panel(
            serde_json::json!({"version":2,"id":self.id,"image":self.view.program.image,"project":project,"navigation":self.snapshot()}),
        );
        state
    }
}
impl ProgramPanel {
    /// Returns the tab text and an optional tooltip.
    ///
    /// The tooltip names the project when the tab shows only one of several project files.
    pub fn tab_label(&self, cx: &App) -> (String, Option<String>) {
        let Some(project) = panel_hub::hub(cx)
            .read(cx)
            .knowledge
            .get(&self.view.program.image)
        else {
            return (self.view.program.name.clone(), None);
        };

        // In a project of several files, such as the members of a static library, the tab
        // names the file and the tooltip names the project as well.
        if project.images.len() > 1 {
            let name = project
                .names
                .get(&self.view.program.image)
                .unwrap_or(&self.view.program.name)
                .clone();
            let tooltip = format!("{} › {name}", project.title());
            (name, Some(tooltip))
        } else {
            (project.title(), None)
        }
    }
}
impl Panel for ProgramPanel {
    fn dropdown_menu(
        &mut self,
        menu: gpui_kit::component::menu::PopupMenu,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::component::menu::PopupMenu {
        crate::workspace::detached::menu_item(menu, cx.entity_id(), window)
    }

    fn title_suffix(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        crate::workspace::tabs::take_search(cx.entity_id(), cx)
    }

    fn title(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (label, tooltip) = self.tab_label(cx);
        let modified = panel_hub::hub(cx)
            .read(cx)
            .knowledge
            .get(&self.view.program.image)
            .is_some_and(|project| project.modified());
        crate::workspace::dock_skin::tab_title(
            cx.entity_id(),
            crate::workspace::dock_skin::panel_title(label, "", cx),
            tooltip.map(Into::into),
            modified,
            cx,
        )
    }
}

//
// MARK: Render
//
impl Render for ProgramPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.track_device_scale(window.scale_factor());
        self.window = Some(crate::workspace::workspaces::id(window));
        self.refresh_decoding(window, cx);
        self.publish(false, cx);
        let selected = self.selected_address();
        let listing = self.view.listing.clone();
        let references = self.view.references.clone();
        let knowledge = crate::project::knowledge::snapshot(&self.view.program.image, cx);

        // Saved signatures outlive the session.
        let saved = self.saved_signatures(knowledge.as_ref(), cx);
        let program = self.view.program.clone();
        let address_width = if self.view.address_digits == 16 {
            128.
        } else {
            72.
        };
        let preferences = crate::windows::preferences::values(cx);
        let weak = cx.entity().downgrade();
        let mode = self.view.navigation.current.presentation;
        let function = self.view.program.function_at(selected);
        let function_available = function.is_some_and(|f| !f.blocks.is_empty());
        let breadcrumb = function
            .map(|f| {
                kirin_app::symbols::name(&program, knowledge.as_deref(), f.start)
                    .unwrap_or(&f.name)
                    .to_owned()
            })
            .unwrap_or_else(|| format!("{}:0x{selected:x}", self.view.program.address_space));
        let toolbar = div()
            .flex()
            .h_10()
            .flex_shrink_0()
            .gap_2()
            .min_w_0()
            .items_center()
            .px_2()
            .child(
                Button::new("back")
                    .small()
                    .ghost()
                    .icon(IconName::ChevronLeft)
                    .accessibility_label("Previous location")
                    .disabled(!self.view.navigation.can_go_back())
                    .tooltip("Previous location (Alt+Left)")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.history(true, cx);
                    })),
            )
            .child(
                Button::new("forward")
                    .small()
                    .ghost()
                    .icon(IconName::ChevronRight)
                    .accessibility_label("Next location")
                    .disabled(!self.view.navigation.can_go_forward())
                    .tooltip("Next location (Alt+Right)")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.history(false, cx);
                    })),
            )
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .text_sm()
                    .text_ellipsis()
                    .font_family(cx.theme().mono_font_family.clone())
                    .text_color(cx.theme().muted_foreground)
                    .child(breadcrumb),
            )
            .when(
                panel_hub::hub(cx)
                    .read(cx)
                    .decoding
                    .contains(&program.image),
                |toolbar| {
                    toolbar.child(
                        div()
                            .id("decoding-functions")
                            .flex()
                            .child(gpui_kit::component::spinner::Spinner::new().small())
                            .tooltip(|window, cx| {
                                gpui_kit::component::tooltip::Tooltip::new("Decoding functions")
                                    .build(window, cx)
                            }),
                    )
                },
            )
            .when(!self.notes.is_empty(), |toolbar| {
                let notes_view = cx.entity().downgrade();
                let notes_list = self.notes_list.clone();
                let count = self.notes.len();
                toolbar.child(
                    Popover::new("program-analysis-notes")
                        .trigger(
                            Button::new("analysis-notes")
                                .small()
                                .ghost()
                                .icon(
                                    gpui_kit::component::Icon::new(IconName::TriangleAlert)
                                        .text_color(cx.theme().warning),
                                )
                                .accessibility_label(format!("Show {count} analysis notes"))
                                .tooltip(format!("Analysis notes ({count})")),
                        )
                        .content(move |_, window, cx| {
                            let notes_view = notes_view.clone();
                            div()
                                .w(px((f32::from(window.viewport_size().width) - 32.)
                                    .clamp(240., 480.)))
                                .flex()
                                .flex_col()
                                .gap_2()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::MEDIUM)
                                        .child("Analysis notes"),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(
                                            "Analysis coverage and diagnostics for this binary.",
                                        ),
                                )
                                .child(
                                    list(notes_list.clone(), move |index, _, cx| {
                                        let note = notes_view
                                            .upgrade()
                                            .and_then(|view| {
                                                view.read(cx).notes.get(index).cloned()
                                            })
                                            .unwrap_or_default();
                                        div()
                                            .w_full()
                                            .text_sm()
                                            .py_1()
                                            .child(note)
                                            .into_any_element()
                                    })
                                    .w_full()
                                    .text_sm()
                                    .h(px((f32::from(window.viewport_size().height) - 180.)
                                        .clamp(96., 320.))),
                                )
                        }),
                )
            })
            .child(
                TabBar::new("program-presentation")
                    .small()
                    .segmented()
                    .flex_shrink_0()
                    .selected_index(usize::from(mode == Presentation::Graph))
                    .child(
                        Tab::new()
                            .label("Linear")
                            .aria_label("Linear assembly")
                            .tooltip(|window, cx| {
                                Tooltip::new("Show the linear listing")
                                    .action(
                                        &*crate::keybindings::command_action("kirin.toggle-graph"),
                                        None,
                                    )
                                    .build(window, cx)
                            }),
                    )
                    .child(
                        Tab::new()
                            .label("Graph")
                            .aria_label("Function control-flow graph")
                            .disabled(function.is_none_or(|f| f.blocks.is_empty()))
                            .tooltip(move |window, cx| {
                                let tooltip = Tooltip::new(if function_available {
                                    "Show this function’s control flow"
                                } else {
                                    "No decoded control flow at this location"
                                });

                                if function_available {
                                    tooltip.action(
                                        &*crate::keybindings::command_action("kirin.toggle-graph"),
                                        None,
                                    )
                                } else {
                                    tooltip
                                }
                                .build(window, cx)
                            }),
                    )
                    .on_click(cx.listener(|this, index: &usize, _, cx| {
                        this.change_presentation(
                            if *index == 0 {
                                Presentation::Linear
                            } else {
                                Presentation::Graph
                            },
                            cx,
                        )
                    })),
            );
        let content = if mode == Presentation::Linear {
            let selection_key = (
                program.image.clone(),
                program.revision,
                knowledge.as_ref().map(|k| k.revision()),
                preferences.linear_comments,
            );

            if self.listing_selection_key.as_ref() != Some(&selection_key) {
                self.listing_selection = Default::default();
                self.listing_selection_key = Some(selection_key);
            }
            let selected_range = self.view.navigation.current.selection.clone();
            let cursor = self
                .selection_anchor
                .map_or(self.selected_address(), |(_, head)| head);
            let content_width = self.linear_width(cx);
            let scale = self.linear_scale();
            let row_height = self.linear_row_height();
            let font_size = cx.theme().font_size * scale;

            // Leave a viewport of empty space below the last row so a navigation target can
            // reach the top even in a short listing.
            let trailing_rows =
                (f32::from(window.viewport_size().height) / row_height).ceil() as usize;
            let selection = self.listing_selection.clone();
            let selection_scroll = self.scroll.local.clone();
            let listing_width = f32::from(self.scroll.0.borrow().base_handle.bounds().size.width);
            let show_arrows = preferences.linear_arrows
                && (listing_width == 0. || listing_width >= arrows::MIN_LISTING_WIDTH);
            let content_width = if show_arrows {
                content_width + f32::from(arrows::width(scale)) + 8. * scale
            } else {
                content_width
            };
            let row_count = self.scroll.configure(
                self.view.listing.len().saturating_add(trailing_rows as u64),
                row_height,
                f32::from(self.linear_bounds.size.height),
            );
            let row_origin = self.scroll.origin();
            let arrow_references = references.clone();
            let arrow_listing = listing.clone();
            let sticky_program = program.clone();
            let sticky_listing = listing.clone();

            // A single row renderer serves the list and the sticky function heading, which
            // must look exactly like the heading row it stands for.
            let render_row = std::rc::Rc::new(
                move |index: usize,
                      visible_arrows: &std::rc::Rc<
                    Vec<kirin_app::program_view::branch_arrows::Arrow>,
                >,
                      sticky: bool,
                      cx: &mut App|
                      -> AnyElement {
                    // The sticky copy paints plain text, because selection runs belong to the
                    // row in the list.
                    let run = |order: u64,
                               text: String,
                               styles: Vec<(std::ops::Range<usize>, HighlightStyle)>,
                               links: Option<listing_selection::Links>,
                               cx: &mut App|
                     -> AnyElement {
                        if sticky {
                            div()
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .child(StyledText::new(text).with_highlights(styles))
                                .into_any_element()
                        } else {
                            selection
                                .linked_text(
                                    order,
                                    text,
                                    styles,
                                    (selection_scroll.clone(), row_origin),
                                    links,
                                    cx,
                                )
                                .into_any_element()
                        }
                    };
                    let Some(row) = listing.row(index as u64) else {
                        return div()
                            .id(index)
                            .h(px(row_height))
                            .w_full()
                            .into_any_element();
                    };
                    let selection_parts = kirin_app::program_view::linear::selection_parts(
                        &program,
                        &row,
                        knowledge.as_deref(),
                        preferences.linear_comments,
                    );
                    let address = row.address();
                    let byte_count = row.byte_len();
                    let raw = matches!(&row, Row::Undefined { .. });
                    let row_bounds = match &row {
                        Row::Undefined { start, end } => Some((*start, *end)),
                        _ => None,
                    };
                    let byte_limit = if raw { 16 } else { BYTE_PREVIEW_BYTES };
                    let bytes = kirin_app::program_view::bytes::row(
                        &program,
                        address,
                        byte_count.min(byte_limit),
                    );
                    let mut byte_text = bytes.hex;

                    if byte_count > byte_limit {
                        byte_text.push_str(" …");
                    }
                    let effective_name =
                        kirin_app::symbols::name(&program, knowledge.as_deref(), address);
                    let inline_label =
                        kirin_app::symbols::label(&program, knowledge.as_deref(), address)
                            .filter(|_| !matches!(&row, Row::Function { .. } | Row::Data { .. }))
                            // Show each label once per address. The label of a byte row sits
                            // past its text column, often out of sight, so the heading just
                            // above it takes the label instead. Other rows show their own.
                            .filter(|_| {
                                let at = |index: u64| {
                                    listing.row(index).filter(|r| r.address() == address)
                                };

                                match &row {
                                    Row::Region { .. } | Row::Gap { .. } => {
                                        matches!(at(index as u64 + 1), Some(Row::Undefined { .. }))
                                    }
                                    Row::Undefined { .. } => {
                                        index == 0
                                            || !matches!(
                                                at(index as u64 - 1),
                                                Some(Row::Region { .. } | Row::Gap { .. })
                                            )
                                    }
                                    _ => true,
                                }
                            })
                            .filter(|_| !program.functions.starting_at(address).is_some())
                            .map(str::to_owned);
                    // Branch targets inside a function get a muted automatic label until
                    // the user names them.
                    let auto_label = (inline_label.is_none()
                        && matches!(&row, Row::Instruction { .. })
                        && references.incoming(address).iter().any(|r| {
                            matches!(
                                r.kind,
                                kirin_core::program::ReferenceKind::Branch
                                    | kirin_core::program::ReferenceKind::ConditionalBranch
                            )
                        })
                        && program
                            .function_at(address)
                            .is_some_and(|f| f.start != address))
                    .then(|| kirin_app::symbols::local_label(address));
                    let register_accesses: Vec<_> = match &row {
                        Row::Instruction { .. } => program
                            .instructions
                            .binary_search_by_key(&address, |instruction| instruction.address)
                            .map(|at| {
                                kirin_app::symbols::register_accesses(
                                    &program,
                                    knowledge.as_deref(),
                                    &program.instructions[at],
                                )
                            })
                            .into_iter()
                            .flatten()
                            .collect(),
                        _ => Vec::new(),
                    };
                    let syntax = match &row {
                        Row::Instruction {
                            mnemonic,
                            operands,
                            target,
                            ..
                        } => Some(kirin_app::program_view::assembly::instruction(
                            &program.architecture,
                            mnemonic,
                            &kirin_app::symbols::operands(
                                &program,
                                knowledge.as_deref(),
                                address,
                                operands,
                                *target,
                            ),
                            true,
                        )),
                        Row::Function { name, .. } => {
                            Some(kirin_app::program_view::assembly::label(
                                effective_name.unwrap_or(name),
                            ))
                        }
                        Row::Data {
                            label,
                            display,
                            target,
                            ..
                        } => Some(kirin_app::program_view::assembly::data(
                            effective_name.unwrap_or(label),
                            &kirin_app::program_view::linear::data_text(
                                &program,
                                knowledge.as_deref(),
                                display,
                                *target,
                            ),
                        )),
                        Row::Field {
                            path,
                            type_text,
                            value,
                            target,
                            ..
                        } if !path.is_empty() => {
                            let display = if value.is_empty() {
                                type_text.clone()
                            } else {
                                format!("{type_text} {value}")
                            };
                            Some(kirin_app::program_view::assembly::data(
                                path,
                                &kirin_app::program_view::linear::data_text(
                                    &program,
                                    knowledge.as_deref(),
                                    &display,
                                    *target,
                                ),
                            ))
                        }

                        // Bytes that no field covers show their type and bytes, muted.
                        Row::Field {
                            type_text, value, ..
                        } => Some(kirin_app::program_view::assembly::instruction(
                            "", type_text, value, false,
                        )),
                        _ => None,
                    };
                    let heading = matches!(&row, Row::Function { .. });
                    let data_target = match &row {
                        Row::Data { target, .. } | Row::Field { target, .. } => *target,
                        _ => None,
                    };

                    // Fields are indented one level from the heading of their item.
                    let field_depth = match &row {
                        Row::Field { depth, .. } => depth.saturating_add(1),
                        _ => 0,
                    };
                    let gutter = show_arrows.then(|| {
                        arrows::cell(
                            visible_arrows,
                            &row,
                            cursor,
                            (index as u64).saturating_sub(row_origin) as f32 * row_height,
                            scale,
                            weak.clone(),
                            cx,
                        )
                    });
                    let heading_facts = heading
                        .then(|| {
                            program
                                .functions
                                .binary_search_by_key(&address, |f| f.start)
                                .ok()
                        })
                        .flatten()
                        .map(|index| {
                            let function = &program.functions[index];
                            let mut facts = kirin_app::program_view::linear::size_text(
                                function.end.saturating_sub(function.start),
                            );

                            // Look up only this visible heading. Copying every saved
                            // prototype per frame would scale with the project.
                            let hub = panel_hub::hub(cx);
                            let hub = hub.read(cx);

                            if let Some(signature) = hub
                                .signatures
                                .get(&(program.image.clone(), function.start))
                                .or_else(|| saved.get(&function.start))
                            {
                                facts = format!("{signature} · {facts}");
                            }
                            if function.noreturn {
                                facts.push_str(" · does not return");
                            }
                            if let Some(link) = kirin_app::linkage::at(&program, address) {
                                facts = format!("{facts} · {}", link.describe());
                            }
                            if let Some(matched) = program.library_functions.get(&function.start) {
                                facts = format!("{facts} · {}", matched.describe());
                            }
                            facts
                        });
                    let muted = matches!(
                        &row,
                        Row::Undefined { .. }
                            | Row::Unmapped { .. }
                            | Row::Gap { .. }
                            | Row::Padding { .. }
                    ) || matches!(&row, Row::Field { path, .. } if path.is_empty());

                    // Long unclassified runs show a heading and collapsed filler. Their label
                    // sits in the byte column, level with the hex of the surrounding lines.
                    let span = match &row {
                        Row::Gap { start, end } => Some((
                            *start..*end,
                            kirin_app::program_view::linear::gap_text(*start, *end),
                        )),
                        Row::Region {
                            start,
                            end,
                            name,
                            permissions,
                        } => Some((
                            *start..*end,
                            kirin_app::program_view::linear::region_text(
                                name,
                                permissions,
                                *start,
                                *end,
                            ),
                        )),
                        Row::Padding { start, end, fill } => Some((
                            *start..*end,
                            format!(
                                "▸ {}",
                                kirin_app::program_view::linear::padding_text(*start, *end, fill)
                            ),
                        )),
                        _ => None,
                    };
                    let region = matches!(&row, Row::Region { .. });

                    // Run and region headings have no bytes. A click selects their whole
                    // range.
                    let gap = region || matches!(&row, Row::Gap { .. });

                    // The last row of a function or headed run closes its section with a
                    // border, unless the next row is a heading whose top border already
                    // separates them.
                    let closes = !sticky
                        && !matches!(
                            &row,
                            Row::Function { .. } | Row::Gap { .. } | Row::Region { .. }
                        )
                        && !matches!(
                            listing.row(index as u64 + 1),
                            Some(Row::Function { .. } | Row::Gap { .. } | Row::Region { .. })
                        )
                        && kirin_app::program_view::sticky::section(&program, &listing, address)
                            .is_some_and(|(_, end)| {
                                address.saturating_add(byte_count.max(1)) >= end
                            });
                    // Collapsed padding counts as selected if any of its bytes is selected.
                    let padding_selected = match &row {
                        Row::Padding { start, end, .. } => match selected_range.byte_ranges() {
                            Some(ranges) => ranges.iter().any(|r| r.start < *end && *start < r.end),
                            None => {
                                (*start..*end).contains(&selected_range.location().virtual_address)
                            }
                        },
                        _ => false,
                    };
                    let reference_count = match &row {
                        Row::Data { .. } => references.incoming_item(&program, address).len(),
                        _ => references.incoming(address).len(),
                    };

                    // A region heading shares the address of its first item, and that item
                    // shows the reference count itself.
                    let show_reference_count = reference_count > 0
                        && !region
                        && (heading || !program.functions.starting_at(address).is_some());
                    let reference_view = weak.clone();
                    let field_path = match &row {
                        Row::Field { path, .. } if !path.is_empty() => Some(path.clone()),
                        _ => None,
                    };
                    let (text, _target, selectable) = match row {
                        Row::Function { name, .. } => (format!("{name}:"), None, true),
                        Row::Instruction {
                            mnemonic,
                            operands,
                            target,
                            ..
                        } => (format!("{mnemonic:<10} {operands}"), target, true),
                        Row::Data {
                            label,
                            display,
                            target,
                            ..
                        } => (format!("{label}: {display}"), target, true),
                        Row::Undefined { start, end } => {
                            let status = if bytes.unavailable == 0 {
                                String::new()
                            } else {
                                format!(
                                    "{} of {} bytes unavailable",
                                    bytes.unavailable,
                                    end - start
                                )
                            };
                            (status, None, true)
                        }
                        Row::Unmapped { start, end } => (
                            format!("Unmapped to 0x{end:x} ({} bytes)", end - start),
                            None,
                            false,
                        ),
                        Row::Gap { .. } | Row::Region { .. } => (String::new(), None, false),
                        Row::Padding { .. } => (String::new(), None, true),
                        Row::Field {
                            path,
                            type_text,
                            value,
                            target,
                            ..
                        } => (format!("{path}: {type_text} {value}"), target, true),
                    };
                    let selected = selectable
                        && !heading
                        && !raw
                        && (selected_range.contains(address) || padding_selected);
                    let annotation = selection_parts[2].clone().unwrap_or_default();
                    let cells = row_bounds.map(|(start, end)| raw_row::Cells {
                        program: &program,
                        start,
                        end,
                        selection: &selected_range,
                        cursor,
                        view: weak.clone(),
                    });
                    let run_range = span.as_ref().map(|(range, _)| range.clone());
                    let view = weak.clone();
                    let drag_view = weak.clone();
                    let menu_view = weak.clone();
                    let address_view = weak.clone();
                    div()
                        .id(index)
                        .w_full()
                        .min_w(px(content_width))
                        .whitespace_nowrap()
                        .h(px(row_height))
                        // Spacing scales with the zoom like the text, so columns keep their
                        // proportions and Ctrl+wheel keeps its horizontal anchor.
                        .px(px(12. * scale))
                        .font_family(cx.theme().font_family.clone())
                        .text_size(font_size * 0.875)
                        .flex()
                        .items_center()
                        .gap(px(6. * scale))
                        .when(muted, |row| row.text_color(cx.theme().muted_foreground))
                        .when(gap && !region, |row| {
                            // An opaque background lets the heading pin over the rows like a
                            // function heading.
                            row.bg(cx.theme().background)
                                .border_t_1()
                                .border_color(cx.theme().border.opacity(0.6))
                        })
                        // A region boundary is the strongest break. It uses a heavier colored
                        // rule and colored text with no band, so it stands apart from the grey
                        // band of function headings and from the selection fill.
                        .when(region, |row| {
                            row.bg(cx.theme().background)
                                .text_color(cx.theme().info)
                                .font_weight(FontWeight::SEMIBOLD)
                                .border_t_2()
                                .border_color(cx.theme().info)
                        })
                        .when(closes, |row| {
                            // Match the border of the section heading.
                            let color = if program.function_at(address).is_some() {
                                cx.theme().border
                            } else {
                                cx.theme().border.opacity(0.6)
                            };
                            row.border_b_1().border_color(color)
                        })
                        .when(heading, |row| {
                            row.font_weight(FontWeight::SEMIBOLD)
                                .bg(cx.theme().secondary)
                                .border_t_1()
                                .border_color(cx.theme().border)
                        })
                        .when(selected, |row| row.bg(cx.theme().selection))
                        .when_some(gutter, |line, gutter| line.child(gutter))
                        .child(
                            div()
                                .font_family(cx.theme().mono_font_family.clone())
                                .w(px(address_width * scale))
                                .flex_shrink_0()
                                .relative()
                                // The address of a selected row takes the accent color, so
                                // the selection is easy to follow down the column.
                                .text_color(if selected {
                                    cx.theme().primary
                                } else {
                                    cx.theme().muted_foreground.opacity(0.65)
                                })
                                .child(format!("{address:08x}"))
                                .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                                    if event.click_count == 2 && selectable {
                                        let _ = address_view.update(cx, |panel, cx| {
                                            panel.follow_at(address, window, cx)
                                        });
                                        cx.stop_propagation();
                                    }
                                }),
                        )
                        .when(preferences.linear_bytes || raw || span.is_some(), |row| {
                            let wide = raw || span.is_some();
                            row.child(
                                div()
                                    .font_family(cx.theme().mono_font_family.clone())
                                    // Heading text may be longer than the column. The column
                                    // widens rather than letting text run under the label.
                                    .map(|column| {
                                        let width =
                                            px(if wide { 360. } else { BYTE_PREVIEW_WIDTH }
                                                * scale);
                                        if span.is_some() {
                                            column.min_w(width).whitespace_nowrap()
                                        } else {
                                            column.w(width)
                                        }
                                    })
                                    .flex_shrink_0()
                                    .text_size(font_size * 0.75)
                                    .text_color(if region {
                                        cx.theme().info
                                    } else {
                                        cx.theme().muted_foreground
                                    })
                                    .map(|column| match (&cells, &span) {
                                        (Some(cells), _) => {
                                            column.child(cells.hex(px(360. * scale), cx))
                                        }
                                        (None, Some((_, label))) => column.child(label.clone()),
                                        (None, None) => column.child(if heading {
                                            "FUNCTION".to_owned()
                                        } else {
                                            byte_text
                                        }),
                                    }),
                            )
                        })
                        .child(
                            div()
                                .font_family(cx.theme().mono_font_family.clone())
                                .min_w_0()
                                .flex_1()
                                .flex()
                                .items_center()
                                .gap_4()
                                // Nested fields indent under their record.
                                .when(field_depth > 0, |body| {
                                    body.pl(px(f32::from(field_depth) * 16. * scale))
                                })
                                .when_some(cells.as_ref(), |body, cells| {
                                    body.child(cells.text(px(8. * scale), cx))
                                })
                                .when_some(inline_label, |body, label| {
                                    let line = kirin_app::program_view::assembly::label(&label);
                                    let styles =
                                        crate::widgets::assembly_style::highlights(&line, cx);
                                    body.child(run(
                                        index as u64 * 3,
                                        selection_parts[0].clone().unwrap_or(line.text),
                                        styles,
                                        None,
                                        cx,
                                    ))
                                })
                                .child({
                                    // Ranges of operands that name an import stub or slot.
                                    // They are colored like imports in the Inventory.
                                    let mut imported: Vec<std::ops::Range<usize>> = Vec::new();
                                    let links = syntax.as_ref().and_then(|line| {
                                        if heading {
                                            return None;
                                        }
                                        let ranges = if let Some(target) = data_target {
                                            kirin_app::symbols::data_reference_ranges(
                                                &program, line, target,
                                            )
                                        } else {
                                            let instruction = program
                                                .instructions
                                                .binary_search_by_key(&address, |instruction| {
                                                    instruction.address
                                                })
                                                .ok()
                                                .map(|index| &program.instructions[index])?;
                                            kirin_app::symbols::reference_ranges(
                                                &program,
                                                knowledge.as_deref(),
                                                instruction,
                                                line,
                                            )
                                        };

                                        if ranges.is_empty() {
                                            return None;
                                        }
                                        imported = ranges
                                            .iter()
                                            .filter(|(_, target)| {
                                                matches!(
                                                    kirin_app::linkage::at(&program, *target),
                                                    Some(kirin_app::linkage::Link::Import(_))
                                                )
                                            })
                                            .map(|(range, _)| range.clone())
                                            .collect();
                                        let view = weak.clone();
                                        let hover_view = weak.clone();
                                        Some(listing_selection::Links {
                                            hover: Some(std::rc::Rc::new(
                                                move |target, rect: Bounds<Pixels>, window, cx| {
                                                    let _ = hover_view.update(cx, |panel, cx| {
                                                        panel.hover(
                                                            Some((
                                                                target,
                                                                hover::Kind::Target,
                                                                Some(rect),
                                                                point(rect.left(), rect.bottom()),
                                                            )),
                                                            window,
                                                            cx,
                                                        )
                                                    });
                                                },
                                            )),
                                            ranges,
                                            follow: std::rc::Rc::new(move |target, window, cx| {
                                                let _ = view.update(cx, |panel, cx| {
                                                    window.focus(&panel.focus, cx);
                                                    panel.navigate(target, cx);
                                                });
                                            }),
                                        })
                                    });
                                    let (text, styles) = match syntax {
                                        Some(line) => {
                                            let mut styles =
                                                crate::widgets::assembly_style::highlights(
                                                    &line, cx,
                                                );
                                            for (range, style) in &mut styles {
                                                if imported.iter().any(|import| {
                                                    import.start <= range.start
                                                        && range.end <= import.end
                                                }) {
                                                    style.color = Some(cx.theme().magenta);
                                                }
                                            }
                                            (line.text, styles)
                                        }
                                        None => (text, vec![]),
                                    };
                                    run(
                                        index as u64 * 3 + 1,
                                        selection_parts[1].clone().unwrap_or(text),
                                        styles,
                                        links,
                                        cx,
                                    )
                                })
                                // Registers the instruction reaches through a register,
                                // pointing away from the row, where `◂` names the row.
                                .children(register_accesses.into_iter().enumerate().map(
                                    |(at, access)| {
                                        let view = weak.clone();
                                        div()
                                            .id(SharedString::from(format!(
                                                "listing-register-{index}-{at}"
                                            )))
                                            .flex_shrink_0()
                                            .text_color(cx.theme().muted_foreground.opacity(0.8))
                                            .child(format!("→ {}", access.label))
                                            .when_some(access.target, |chip, target| {
                                                chip.cursor_pointer()
                                                    .hover(|chip| chip.underline())
                                                    .on_click(move |_, _, cx| {
                                                        let _ = view.update(cx, |panel, cx| {
                                                            panel.navigate(target, cx)
                                                        });
                                                    })
                                            })
                                    },
                                ))
                                .when_some(auto_label, |body, label| {
                                    body.child(
                                        div()
                                            .flex_shrink_0()
                                            .text_color(cx.theme().muted_foreground.opacity(0.8))
                                            .child(format!("◂ {label}")),
                                    )
                                })
                                .when_some(heading_facts, |body, facts| {
                                    body.child(
                                        div()
                                            .flex_shrink_0()
                                            .text_size(font_size * 0.85)
                                            .text_color(cx.theme().muted_foreground)
                                            .child(facts),
                                    )
                                })
                                .when(show_reference_count, |body| {
                                    let hover_view = weak.clone();
                                    body.child(
                                        div()
                                            .id(("listing-xrefs-hover", index))
                                            .flex_shrink_0()
                                            .on_hover(move |hovered, window, cx| {
                                                let item = hovered.then(|| {
                                                    let at = window.mouse_position();
                                                    (
                                                        address,
                                                        hover::Kind::References,
                                                        None,
                                                        point(at.x, at.y + px(12.)),
                                                    )
                                                });
                                                let _ = hover_view.update(cx, |panel, cx| {
                                                    panel.hover(item, window, cx)
                                                });
                                            })
                                            // A ghost button drawn at the listing zoom.
                                            // GPUI Kit `Button` has a fixed size.
                                            .child(
                                                div()
                                                    .id(("listing-xrefs", index))
                                                    .px(px(6. * scale))
                                                    .py(px(scale))
                                                    .rounded(px(4. * scale))
                                                    .font_family(cx.theme().font_family.clone())
                                                    .font_weight(FontWeight::NORMAL)
                                                    .text_size(font_size * 0.75)
                                                    .text_color(cx.theme().foreground)
                                                    .cursor_pointer()
                                                    .hover(|label| {
                                                        label.bg(cx.theme().secondary_hover)
                                                    })
                                                    .child(format!("Xrefs ({reference_count})"))
                                                    .on_click(move |_, window, cx| {
                                                        let _ = reference_view.update(
                                                            cx,
                                                            |panel, cx| {
                                                                panel.show_references(
                                                                    address, window, cx,
                                                                )
                                                            },
                                                        );
                                                    }),
                                            ),
                                    )
                                })
                                .when(!annotation.is_empty(), |body| {
                                    body.child(
                                        div()
                                            .flex_shrink_0()
                                            .font_weight(FontWeight::NORMAL)
                                            .text_color(cx.theme().muted_foreground)
                                            .child(run(
                                                index as u64 * 3 + 2,
                                                selection_parts[2].clone().unwrap_or(annotation),
                                                vec![],
                                                None,
                                                cx,
                                            )),
                                    )
                                }),
                        )
                        .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                            if heading {
                                let _ = view.update(cx, |this, cx| {
                                    window.focus(&this.focus, cx);
                                    this.select_function(address, cx);
                                });
                                cx.stop_propagation();
                                return;
                            }

                            // A run heading selects the run. Padding selects its bytes and
                            // expands on a double-click.
                            if let Some(range) = run_range.clone()
                                && (gap || !event.modifiers.shift)
                            {
                                let _ = view.update(cx, |this, cx| {
                                    window.focus(&this.focus, cx);

                                    if event.click_count == 2 && !gap {
                                        this.toggle_padding(address, cx);
                                    } else {
                                        if !gap {
                                            this.begin_row_drag(event.position, window, cx);
                                        }
                                        this.select_span(range, cx);
                                    }
                                });
                                cx.stop_propagation();
                                return;
                            }
                            if !selectable {
                                return;
                            }
                            let _ = view.update(cx, |this, cx| {
                                window.focus(&this.focus, cx);
                                this.begin_row_drag(event.position, window, cx);

                                if event.modifiers.shift {
                                    this.extend_selection(address, cx);
                                } else {
                                    this.select_address(address, cx);
                                }
                            });
                        })
                        .on_mouse_move(move |event, _, cx| {
                            let _ = drag_view.update(cx, |this, cx| {
                                if event.pressed_button != Some(MouseButton::Left) {
                                    this.row_drag = None;
                                    return;
                                }
                                if selectable
                                    && this.row_drag.is_some_and(|start| {
                                        (event.position.y - start.y).abs() > px(3.)
                                    })
                                    && this
                                        .selection_anchor
                                        .is_none_or(|(_, head)| head != address)
                                {
                                    this.extend_selection(address, cx);
                                }
                            });
                        })
                        .context_menu(move |menu, window, cx| {
                            let menu = context_menu::build(&menu_view, address, menu, window, cx);
                            context_menu::field_items(
                                &menu_view,
                                address,
                                field_path.as_deref(),
                                menu,
                                cx,
                            )
                        })
                        .into_any_element()
                },
            );
            let list_row = render_row.clone();
            let list = uniform_list("assembly", row_count, move |range, _, cx| {
                let range = (range.start + row_origin as usize)..(range.end + row_origin as usize);
                let visible_arrows = std::rc::Rc::new(if show_arrows {
                    arrows::visible(&arrow_references.branches, &arrow_listing, &range, cursor)
                } else {
                    vec![]
                });
                range
                    .map(|index| list_row(index, &visible_arrows, false, cx))
                    .collect::<Vec<_>>()
            })
            .track_scroll(&self.scroll)
            .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
            .with_decoration(sticky::Heading {
                program: sticky_program,
                listing: sticky_listing,
                render: render_row.clone(),
                scroll: self.scroll.local.clone(),
                origin: row_origin,
            })
            .size_full();
            let view = cx.entity().downgrade();
            let bounds_view = view.clone();
            let zoom_view = view.clone();
            let minimap = self.render_linear_minimap(cx);
            div()
                .relative()
                .size_full()
                .flex()
                .child(
                    div()
                        .id("linear-scroller")
                        .relative()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .child(
                            canvas(
                                move |bounds, window, cx| {
                                    let _ = bounds_view
                                        .update(cx, |this, _| this.linear_bounds = bounds);
                                    window.insert_hitbox(bounds, HitboxBehavior::Normal)
                                },
                                move |bounds, hitbox, window, _| {
                                    // Handle wheel movement that crosses the local window
                                    // before GPUI clamps it to the edges of the local list.
                                    let pinch_view = zoom_view.clone();
                                    window.on_mouse_event(
                                        move |event: &ScrollEvent, phase, window, cx| {
                                            if phase != DispatchPhase::Capture
                                                || !hitbox.should_handle_scroll(window)
                                            {
                                                return;
                                            }
                                            if !crate::keybindings::command_held(&event.modifiers) {
                                                let _ = zoom_view.update(cx, |this, _| {
                                                    this.cancel_scroll_restore()
                                                });
                                                let delta =
                                                    event.delta.pixel_delta(window.line_height());
                                                if delta.y.abs() >= delta.x.abs()
                                                    && delta.y != px(0.)
                                                {
                                                    let handled = zoom_view
                                                        .update(cx, |this, cx| {
                                                            let handled =
                                                                this.scroll.overflow_scroll(
                                                                    f32::from(delta.y),
                                                                    f32::from(bounds.size.height),
                                                                );
                                                            if handled {
                                                                cx.notify();
                                                            }
                                                            handled
                                                        })
                                                        .unwrap_or(false);
                                                    if handled {
                                                        cx.stop_propagation();
                                                    }
                                                }
                                                return;
                                            }
                                            let delta = event.delta.pixel_delta(px(24.));
                                            let factor = (f32::from(delta.y) * 0.002).exp();
                                            let anchor = point(
                                                f32::from(event.position.x - bounds.left()),
                                                f32::from(event.position.y - bounds.top()),
                                            );
                                            let _ = zoom_view.update(cx, |this, cx| {
                                                this.zoom_by(Some(factor), Some(anchor), cx)
                                            });
                                            cx.stop_propagation();
                                        },
                                    );

                                    // A touchpad pinch zooms like Ctrl+wheel.
                                    window.on_mouse_event(
                                        move |event: &PinchEvent, phase, _, cx| {
                                            if phase != DispatchPhase::Capture
                                                || !bounds.contains(&event.position)
                                            {
                                                return;
                                            }
                                            let anchor = point(
                                                f32::from(event.position.x - bounds.left()),
                                                f32::from(event.position.y - bounds.top()),
                                            );
                                            let _ = pinch_view.update(cx, |this, cx| {
                                                if let Some(factor) = this.pinch.factor(event) {
                                                    this.zoom_by(Some(factor), Some(anchor), cx)
                                                }
                                            });
                                            cx.stop_propagation();
                                        },
                                    );
                                },
                            )
                            .absolute()
                            .size_full(),
                        )
                        .child(self.listing_selection.retain(
                            self.scroll.local.clone(),
                            row_origin,
                            row_height,
                        ))
                        .child(list)
                        .horizontal_scrollbar(&self.scroll)
                        .when(!preferences.linear_minimap, |body| {
                            body.vertical_scrollbar(&self.scroll)
                        })
                        .when(
                            self.linear_reveal_pending
                                || (self.linear_left_pending.get()
                                    && self.linear_width_cache.ready()),
                            |content| {
                                content.child(
                                    canvas(
                                        move |bounds, _, cx| {
                                            if bounds.size.height <= px(0.) {
                                                return;
                                            }
                                            let _ = view.update(cx, |this, cx| {
                                                if this.linear_left_pending.get()
                                                    && this.linear_width_cache.ready()
                                                {
                                                    this.restore_horizontal();
                                                    cx.notify();
                                                }
                                                if !this.linear_reveal_pending {
                                                    return;
                                                }
                                                this.linear_reveal_pending = false;
                                                let top = this
                                                    .view
                                                    .listing
                                                    .row_for_address(
                                                        this.view
                                                            .navigation
                                                            .current
                                                            .viewport
                                                            .linear_top,
                                                    )
                                                    .unwrap_or(0);
                                                let selected = this
                                                    .view
                                                    .listing
                                                    .row_for_address(this.selected_address())
                                                    .unwrap_or(0);
                                                let visible = (f32::from(bounds.size.height)
                                                    / this.linear_row_height())
                                                .floor()
                                                .max(1.)
                                                    as u64;
                                                if selected < top
                                                    || selected >= top.saturating_add(visible)
                                                {
                                                    this.view
                                                        .navigation
                                                        .current
                                                        .viewport
                                                        .linear_top = this.selected_address();
                                                    this.reveal_top();
                                                    panel_hub::notify_session(cx);
                                                }
                                                cx.notify();
                                            });
                                        },
                                        |_, _, _, _| {},
                                    )
                                    .absolute()
                                    .size_full(),
                                )
                            },
                        ),
                )
                .when(preferences.linear_minimap, |body| body.child(minimap))
                .into_any_element()
        } else {
            self.render_graph(window, cx)
        };
        div()
            .key_context("Program")
            .child(hover::listeners(cx.entity().downgrade()))
            .children(self.hover_card(cx))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.row_drag = None),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.row_drag = None),
            )
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &ZoomIn, _, cx| this.zoom(true, cx)))
            .on_action(cx.listener(|this, _: &ZoomOut, _, cx| this.zoom(false, cx)))
            .on_action(cx.listener(|this, _: &ResetZoom, _, cx| this.zoom_by(None, None, cx)))
            .on_action(cx.listener(|this, _: &CopySelection, window, cx| {
                let knowledge = crate::project::knowledge::snapshot(&this.view.program.image, cx);
                let comments = this.listing_selection_key.as_ref().is_none_or(|key| key.3);

                match this.listing_selection.copy_text(|order| {
                    let row = this.view.listing.row(order / 3)?;
                    kirin_app::program_view::linear::selection_parts(&this.view.program, &row, knowledge.as_deref(), comments)[(order % 3) as usize].clone()
                }, cx) {
                    Ok(Some(text)) if !text.is_empty() => {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                        return;
                    }
                    Err(()) => {
                        crate::widgets::alerts::toast(window, crate::widgets::alerts::Tone::Warning, "Selection is too large to copy. Select at most 4,096 listing rows and 1 MiB of text.", cx);
                        return;
                    }
                    _ => {}
                }
                let text = if this.listing_selection.owns_active_selection(cx)
                    || this.graph_selection.owns_active_selection(cx)
                {
                    gpui_kit::base::TextSelection::selected_text(window, cx)
                } else {
                    String::new()
                };
                let text = if text.is_empty() {
                    let knowledge = crate::project::knowledge::snapshot(&this.view.program.image, cx);
                    kirin_app::program_view::copy::selected_rows(
                        &this.view.program,
                        &this.view.listing,
                        &this.view.navigation.current.selection,
                        knowledge.as_deref(),
                    )
                } else {
                    Some(text)
                };

                if let Some(text) = text {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                } else if this.view.navigation.current.selection.is_range() {
                    crate::widgets::alerts::toast(window, crate::widgets::alerts::Tone::Warning, "Selection is too large to copy. Select at most 4,096 listing rows and 1 MiB of text.", cx);
                }
            }))
            .on_action(cx.listener(|this, action: &MoveCursor, window, cx| {
                this.move_cursor(action, window.modifiers().shift, cx)
            }))
            .on_action(cx.listener(|this, _: &Escape, _, cx| {
                if this.view.navigation.current.selection.is_range() {
                    let cursor = this
                        .selection_anchor
                        .map_or(this.selected_address(), |(_, head)| head);
                    this.select_address(cursor, cx);
                } else {
                    this.history(true, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &FollowEdge, _, cx| {
                let target = this
                    .view
                    .program
                    .function_at(this.selected_address())
                    .and_then(|f| {
                        f.blocks.iter().find(|b| {
                            b.start <= this.selected_address() && this.selected_address() < b.end
                        })
                    })
                    .and_then(|b| b.edges.first())
                    .map(|e| e.destination);
                if let Some(target) = target {
                    this.navigate(target, cx);
                }
            }))
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .key_context("ProgramControls")
                    .on_mouse_up(MouseButton::Left, self.refocus_after_click(cx))
                    .flex_shrink_0()
                    .child(toolbar),
            )
            .children(crate::project::analysis::notice(
                &self.view.program,
                self.source().cloned(),
                cx,
            ))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(content),
            )
    }
}

//
// MARK: Scroll helpers
//
/// Returns the logical height at which GPUI lays out a listing row.
///
/// The height is 24px times the zoom, rounded to whole device pixels with halves toward zero.
/// This matches how GPUI snaps explicit sizes.
///
/// At a fractional display scale such as 125%, a whole logical pixel count is not a whole
/// device pixel count. Requesting 29px lays out 28.8px rows, and converting offsets with 29
/// drifts by 0.2px per row, which adds up to thousands of pixels deep in a listing.
fn linear_row_height_for_scale(scale: f32, device_scale: f32) -> f32 {
    let device = (24. * scale * device_scale - 0.5).ceil().max(1.);
    device / device_scale
}

/// Returns the current top, next top, and selection edge rows for a drag auto-scroll step.
fn linear_drag_rows(
    offset: f32,
    row_height: f32,
    height: f32,
    count: u64,
    up: bool,
) -> (u64, u64, u64) {
    let top = (offset / row_height).floor().max(0.) as u64;
    let visible = (height / row_height).floor().max(1.) as u64;
    let next = if up {
        top.saturating_sub(1)
    } else {
        top.saturating_add(1)
            .min(count.saturating_sub(visible))
            .max(top)
    };
    let edge = if up {
        next
    } else {
        next.saturating_add(visible - 1)
    };
    (top, next, edge.min(count.saturating_sub(1)))
}

#[cfg(test)]
mod drag_scroll_tests {
    use super::{linear_drag_rows, linear_row_height_for_scale};

    /// Snaps an explicit logical length to device pixels the way GPUI does.
    fn laid_out(logical: f32, device_scale: f32) -> f32 {
        ((logical * device_scale).abs() - 0.5).ceil() / device_scale
    }

    #[test]
    fn row_heights_match_the_device_pixel_layout() {
        for device_scale in [1., 1.25, 1.5, 1.75, 2., 2.25] {
            let mut zoom = 0.6f32;

            while zoom <= 3. {
                let height = linear_row_height_for_scale(zoom, device_scale);

                // GPUI lays the requested height out unchanged, so pixel to
                // row conversions agree with the list arbitrarily deep.
                assert_eq!(
                    laid_out(height, device_scale),
                    height,
                    "{zoom} @ {device_scale}"
                );
                let device = height * device_scale;
                assert!(
                    (device - device.round()).abs() < 1e-3,
                    "{zoom} @ {device_scale}"
                );
                zoom += 0.01;
            }
        }

        // 125% display, 120% zoom: 36 device pixels, 28.8 logical, not 29.
        assert!((linear_row_height_for_scale(1.2, 1.25) - 28.8).abs() < 1e-4);
    }

    #[test]
    fn zoomed_deep_listing_moves_in_the_drag_direction() {
        // 120% zoom requests 28.8px, but the list lays out rows at 29px.
        // Dividing by 28.8 would turn an upward drag into a forward jump.
        let row_height = linear_row_height_for_scale(1.2, 1.);
        assert_eq!(row_height, 29.);
        let offset = 5_000. * row_height + 10.;
        let (top, next, edge) = linear_drag_rows(offset, row_height, 580., 10_000, true);
        assert_eq!((top, next, edge), (5_000, 4_999, 4_999));
        assert!((next as f32 * 29.) < offset);
        let (top, next, edge) = linear_drag_rows(offset, row_height, 580., 10_000, false);
        assert_eq!((top, next, edge), (5_000, 5_001, 5_020));
        assert!((next as f32 * 29.) > offset);
    }

    #[test]
    fn drag_scroll_stops_at_edges_and_preserves_trailing_space() {
        assert_eq!(linear_drag_rows(0., 24., 240., 100, true), (0, 0, 0));
        assert_eq!(
            linear_drag_rows(90. * 24., 24., 240., 100, false),
            (90, 90, 99)
        );
        assert_eq!(
            linear_drag_rows(95. * 24., 24., 240., 100, false),
            (95, 95, 99)
        );
    }
}
