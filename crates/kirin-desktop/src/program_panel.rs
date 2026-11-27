use crate::panel_hub;
use gpui_kit::component::{
    ActiveTheme, Disableable, IconName, Sizable, WindowExt,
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
use kirin_application::context::ProgramContext;
use kirin_application::navigation::{Navigation, Presentation};
use kirin_application::program_view::ProgramView;
use kirin_domain::program::Row;

pub(super) const BYTE_PREVIEW_BYTES: u64 = 6;
pub(super) const BYTE_PREVIEW_WIDTH: f32 = 140.;

actions!(
    program,
    [
        ZoomIn,
        ZoomOut,
        CopySelection,
        ExtendNext,
        ExtendPrevious,
        NextInstruction,
        PreviousInstruction,
        FollowEdge,
    ]
);

pub fn init(cx: &mut App) {
    crate::commands::bind_program_commands(cx);
    cx.bind_keys([
        KeyBinding::new(
            "ctrl-+",
            ZoomIn,
            Some("Program && !ProgramControls && !Input"),
        ),
        KeyBinding::new(
            "ctrl-=",
            ZoomIn,
            Some("Program && !ProgramControls && !Input"),
        ),
        KeyBinding::new(
            "ctrl--",
            ZoomOut,
            Some("Program && !ProgramControls && !Input"),
        ),
        KeyBinding::new("ctrl-c", CopySelection, Some("Program && !ProgramControls")),
        KeyBinding::new(
            "shift-down",
            ExtendNext,
            Some("Program && !ProgramControls"),
        ),
        KeyBinding::new(
            "shift-up",
            ExtendPrevious,
            Some("Program && !ProgramControls"),
        ),
        KeyBinding::new("down", NextInstruction, Some("Program && !ProgramControls")),
        KeyBinding::new(
            "up",
            PreviousInstruction,
            Some("Program && !ProgramControls"),
        ),
        KeyBinding::new(
            "ctrl-enter",
            FollowEdge,
            Some("Program && !ProgramControls"),
        ),
    ]);
}

pub struct ProgramPanel {
    pub(super) id: u64,
    selection_anchor: Option<(u64, u64)>,
    row_drag: Option<Point<Pixels>>,
    row_drag_task: Option<Task<()>>,
    linear_bounds: Bounds<Pixels>,
    pub(super) notes: Vec<String>,
    source: Option<std::path::PathBuf>,
    pub(super) view: ProgramView,
    pub(super) scroll: UniformListScrollHandle,
    pub(super) minimap_bounds: Bounds<Pixels>,
    pub(super) minimap_drag: Option<f32>,
    pub(super) minimap_selection: Option<(u64, u64)>,
    listing_selection_key: Option<(String, u64, Option<u64>, bool)>,
    pub(super) graph_selection: crate::listing_selection::ListingSelection,
    listing_selection: crate::listing_selection::ListingSelection,
    linear_reveal_pending: bool,
    pub(super) linear_left_pending: std::cell::Cell<bool>,
    pub(super) linear_width_hint: kirin_application::linear::WidthHint,
    pub(super) linear_width_key: Option<(u64, Option<u64>, bool)>,
    pub(super) linear_width_task: Option<Task<()>>,
    pub(super) focus: FocusHandle,
    pub(super) graph: Option<std::sync::Arc<kirin_application::graph::Graph>>,
    pub(super) graph_key: Option<(u64, u64, Option<u64>)>,
    pub(super) graph_fit_pending: bool,
    pub(super) graph_task: Option<Task<()>>,
    pub(super) graph_camera_pending: Option<crate::graph_view::CameraAction>,
    pub(super) graph_bounds: Bounds<Pixels>,
    pub(super) graph_drag: Option<Point<Pixels>>,
    pub(super) graph_overview: crate::graph_view::Overview,
}
impl ProgramPanel {
    pub fn from_view(view: ProgramView, notes: Vec<String>, cx: &mut Context<Self>) -> Self {
        cx.observe(&crate::preferences_ui::state(cx), |_, _, cx| cx.notify())
            .detach();
        cx.observe(&panel_hub::hub(cx), |_, _, cx| cx.notify())
            .detach();
        let panel = Self {
            id: kirin_application::identity::allocate(),
            selection_anchor: None,
            row_drag: None,
            row_drag_task: None,
            linear_bounds: Bounds::default(),
            notes,
            source: None,
            view,
            scroll: UniformListScrollHandle::new(),
            minimap_bounds: Bounds::default(),
            minimap_drag: None,
            minimap_selection: None,
            listing_selection_key: None,
            graph_selection: Default::default(),
            listing_selection: Default::default(),
            linear_reveal_pending: false,
            linear_left_pending: std::cell::Cell::new(true),
            linear_width_hint: Default::default(),
            linear_width_key: None,
            linear_width_task: None,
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
    pub fn set_source(&mut self, source: std::path::PathBuf) {
        self.source = Some(source);
    }
    pub fn prepare_duplicate(&self) -> (ProgramView, Vec<String>, Option<std::path::PathBuf>) {
        let mut view = self.view.clone();
        view.navigation = self.snapshot();
        (view, self.notes.clone(), self.source.clone())
    }
    pub(super) fn record_decode_notes(&mut self, notes: Vec<String>) {
        for note in notes {
            if !self.notes.contains(&note) {
                self.notes.push(note);
            }
        }
    }
    pub(super) fn record_decode_error(
        &mut self,
        address: u64,
        error: String,
        cx: &mut Context<Self>,
    ) {
        self.notes
            .push(format!("Decoding at 0x{address:x} failed: {error}"));
        cx.notify();
    }
    pub fn source(&self) -> Option<&std::path::PathBuf> {
        self.source.as_ref()
    }
    pub fn sample(cx: &mut Context<Self>) -> Self {
        Self::from_view(
            ProgramView::new(kirin_domain::program::sample()).expect("valid fixture"),
            vec![],
            cx,
        )
    }
    pub fn prepare_restore(
        value: &serde_json::Value,
    ) -> Result<(ProgramView, Vec<String>), String> {
        let (program, notes) = match value["image"].as_str() {
            Some(image) if image != "kirin.sample.v1" => {
                let source = value["source"]
                    .as_str()
                    .filter(|source| !source.is_empty())
                    .ok_or("This program has no source binary. Open the binary again.")?;
                if !std::path::Path::new(source).is_file() {
                    return Err(format!("The source binary is unavailable: {source}"));
                }
                let opened = kirin_application::open::restore(image)?;
                (opened.program, opened.notes)
            }
            Some("kirin.sample.v1") if std::env::args().any(|arg| arg == "--sample") => {
                (kirin_domain::program::sample(), vec![])
            }
            _ => return Err("Open a binary to create a program view.".into()),
        };
        let mut view = ProgramView::new(program).map_err(str::to_owned)?;
        if let Ok(navigation) = serde_json::from_value::<Navigation>(value["navigation"].clone())
            && navigation.current.location.image == view.program.image
        {
            view.navigation = navigation;
        }
        Ok((view, notes))
    }
    pub fn restore(
        value: &serde_json::Value,
        view: ProgramView,
        notes: Vec<String>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut panel = Self::from_view(view, notes, cx);
        if let Some(id) = value["id"].as_u64().filter(|id| *id != 0) {
            panel.id = id;
            kirin_application::identity::reserve(id);
        }
        panel.source = serde_json::from_value(value["source"].clone()).ok();
        panel.restore_scroll();
        panel
    }
    fn publish(&self, active: bool, cx: &mut Context<Self>) {
        self.publish_context(active, active, cx);
    }
    fn publish_context(&self, active: bool, claim_selection: bool, cx: &mut Context<Self>) {
        let hub = panel_hub::hub(cx);
        let weak = cx.entity().downgrade();
        hub.update(cx, |hub, cx| {
            let selection = self.view.navigation.current.selection.clone();
            let changed = hub.contexts.get(&self.id).is_none_or(|context| {
                context.selection != selection
                    || context.program.revision != self.view.program.revision
            });
            let newly_active = active && hub.sources.last_active.get(&1) != Some(&self.id);
            let owner_changed =
                claim_selection && hub.selection_owners.insert(self.id, self.id) != Some(self.id);
            hub.sources.programs.insert(self.id, 1);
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
            if active || !hub.sources.last_active.contains_key(&1) {
                hub.sources.activate_program(self.id);
            }
            if changed || newly_active || owner_changed {
                cx.notify();
            }
        });
        crate::knowledge_ui::ensure(self.view.program.clone(), self.source.clone(), false, cx);
    }
    pub(super) fn linear_scale(&self) -> f32 {
        self.view
            .navigation
            .current
            .viewport
            .linear_scale
            .clamp(0.6, 3.)
    }
    pub(super) fn linear_row_height(&self) -> f32 {
        // UniformList lays out rows on whole pixels. Keep the requested height
        // and pixel-to-row conversions identical: fractional error accumulates
        // into many rows deep in a zoomed listing.
        linear_row_height_for_scale(self.linear_scale())
    }

    fn zoom(&mut self, zoom_in: bool, cx: &mut Context<Self>) {
        let factor = if zoom_in { 1.2 } else { 1. / 1.2 };
        if self.view.navigation.current.presentation == Presentation::Graph {
            let viewport = &mut self.view.navigation.current.viewport;
            viewport.graph_scale = (viewport.graph_scale * factor).clamp(0.15, 3.);
            self.graph_changed(cx);
        } else {
            let old_row_height = self.linear_row_height();
            let old_scale = self.linear_scale();
            let scale = (old_scale * factor).clamp(0.6, 3.);
            let offset = self.scroll.0.borrow().base_handle.offset();
            self.view.navigation.current.viewport.linear_scale = scale;
            self.scroll
                .0
                .borrow()
                .base_handle
                .set_offset(offset * (self.linear_row_height() / old_row_height));
            panel_hub::notify_session(cx);
            cx.notify();
        }
    }
    pub(super) fn snapshot(&self) -> Navigation {
        let mut navigation = self.view.navigation.clone();
        if navigation.current.presentation == Presentation::Linear {
            let state = self.scroll.0.borrow();
            if !self.linear_left_pending.get() {
                navigation.current.viewport.linear_left =
                    f32::from(-state.base_handle.offset().x).max(0.);
            }
            if state.deferred_scroll_to_item.is_none() {
                let top = ((f32::from(-state.base_handle.offset().y) / self.linear_row_height())
                    .max(0.) as u64)
                    .min(self.view.listing.len().saturating_sub(1));
                if let Some(row) = self.view.listing.row(top) {
                    navigation.scroll_linear(row.address());
                }
            }
        }
        navigation
    }
    pub(super) fn history(&mut self, back: bool, cx: &mut Context<Self>) {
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
    fn step(&mut self, direction: i64, cx: &mut Context<Self>) {
        self.selection_anchor = None;
        if let Some(row) = self.view.step(direction > 0) {
            if self.view.navigation.current.presentation == Presentation::Graph {
                self.reveal_graph_selection(cx);
            } else {
                self.scroll
                    .scroll_to_item(row as usize, ScrollStrategy::Nearest);
            }
            self.publish(true, cx);
            cx.emit(PanelEvent::LayoutChanged);
            panel_hub::notify_session(cx);
            cx.notify();
        }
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
                        this.view.listing.len(),
                        direction < 0,
                    );
                    if let Some(row) = this.view.listing.row(edge)
                        && !matches!(row, Row::Function { .. } | Row::Unmapped { .. })
                    {
                        let address = row.address();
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
    pub(super) fn select_block(&mut self, address: u64, cx: &mut Context<Self>) {
        if self.view.select_block(address).is_ok() {
            self.selection_anchor = Some((address, address));
            self.publish(true, cx);
            cx.notify();
        }
    }
    pub(super) fn select_function(&mut self, address: u64, cx: &mut Context<Self>) {
        if let Some(function) = self
            .view
            .program
            .functions
            .iter()
            .find(|f| f.start == address)
        {
            let range = function.start..function.end;
            if self.view.select_range(range).is_ok() {
                self.selection_anchor = Some((address, address));
                self.publish(true, cx);
                cx.notify();
            }
        }
    }
    pub(super) fn extend_selection(&mut self, address: u64, cx: &mut Context<Self>) {
        let anchor = self
            .selection_anchor
            .map_or(self.view.selected_address(), |(anchor, _)| anchor);
        let end_of = |address: u64| {
            if let Some(instruction) = self
                .view
                .program
                .instructions
                .iter()
                .find(|i| i.address == address)
            {
                return address.saturating_add(instruction.bytes.len() as u64);
            }
            self.view
                .listing
                .row_for_address(address)
                .and_then(|index| self.view.listing.row(index))
                .map_or(address + 1, |row| {
                    address.saturating_add(row.byte_len().max(1))
                })
        };
        let range = anchor.min(address)..end_of(anchor.max(address));
        if self.view.select_range(range).is_ok() {
            self.selection_anchor = Some((anchor, address));
            self.publish(true, cx);
            panel_hub::notify_session(cx);
            cx.notify();
        }
    }
    fn extend_step(&mut self, forward: bool, cx: &mut Context<Self>) {
        let anchor = self
            .selection_anchor
            .unwrap_or((self.view.selected_address(), self.view.selected_address()));
        let mut cursor = self.view.clone();
        if cursor.select(anchor.1).is_ok()
            && let Some(row) = cursor.step(forward)
        {
            self.selection_anchor = Some(anchor);
            self.extend_selection(cursor.selected_address(), cx);
            self.scroll
                .scroll_to_item(row as usize, ScrollStrategy::Nearest);
        }
    }
    pub(super) fn restore_scroll(&self) {
        self.linear_left_pending.set(true);
        if let Some(row) = self
            .view
            .listing
            .row_for_address(self.view.navigation.current.viewport.linear_top)
        {
            self.scroll
                .scroll_to_item_strict(row as usize, ScrollStrategy::Top);
        }
    }
    pub(super) fn restore_horizontal(&self) {
        let left = self.view.navigation.current.viewport.linear_left;
        let left = if left.is_finite() { left.max(0.) } else { 0. };
        let handle = &self.scroll.0.borrow().base_handle;
        handle.set_offset(point(px(-left), handle.offset().y));
        self.linear_left_pending.set(false);
    }
    pub(super) fn jump(
        &mut self,
        jump: kirin_application::program_view::Jump,
        cx: &mut Context<Self>,
    ) {
        if let Ok(destination) = self.view.destination(jump) {
            self.navigate(destination, cx);
        }
    }
    pub fn navigate(&mut self, address: u64, cx: &mut Context<Self>) {
        self.selection_anchor = None;
        self.view.navigation = self.snapshot();
        if self.view.navigate(address).is_err() {
            return;
        }
        self.restore_scroll();
        if self.view.navigation.current.presentation == Presentation::Graph {
            self.center_graph(cx);
        }
        self.publish(true, cx);
        cx.emit(PanelEvent::LayoutChanged);
        panel_hub::notify_session(cx);
        cx.notify();
    }
    fn change_presentation(&mut self, mode: Presentation, cx: &mut Context<Self>) {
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
    pub(super) fn go_to(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let context = self.context_at(self.selected_address(), cx);
        crate::goto_ui::open(cx.entity().downgrade(), context, window, cx);
    }
    pub(super) fn inspect_bytes(
        &mut self,
        address: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let context = self.context_at(address, cx);
        crate::bytes_ui::open(cx.entity().downgrade(), context, window, cx);
    }
    pub(super) fn follow_at(&mut self, address: u64, _window: &mut Window, cx: &mut Context<Self>) {
        let targets = self.view.references.targets(&self.view.program, address);
        if targets.len() == 1 {
            self.navigate(targets[0].target, cx);
        } else if !targets.is_empty() {
            let context = self.context_at(address, cx);
            crate::reference_ui::open(context, cx.entity().downgrade(), true, cx);
        }
    }
    pub(super) fn show_references(
        &mut self,
        address: u64,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let context = self.context_at(address, cx);
        crate::reference_ui::open(context, cx.entity().downgrade(), false, cx);
    }
    pub(super) fn context_at(&mut self, address: u64, cx: &mut Context<Self>) -> ProgramContext {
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
    pub(super) fn select_address(&mut self, address: u64, cx: &mut Context<Self>) {
        self.selection_anchor = None;
        if self.view.select(address).is_err() {
            return;
        }
        self.publish(true, cx);
        cx.emit(PanelEvent::LayoutChanged);
        panel_hub::notify_session(cx);
        cx.notify();
    }
    /// A linked editor publishes the same semantic selection without changing focus/history.
    pub(crate) fn sync_selection(
        &mut self,
        selection: kirin_domain::Selection,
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
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.publish(false, cx);
    }
    fn set_active(&mut self, active: bool, _: &mut Window, cx: &mut Context<Self>) {
        self.publish_context(active, false, cx);
    }
    fn on_removed(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let id = self.id;
        panel_hub::hub(cx).update(cx, |hub, cx| {
            hub.sources.close(id);
            hub.views.remove(&id);
            hub.selection_owners.remove(&id);
            hub.contexts.remove(&id);
            cx.notify();
        });
        crate::decode_ui::cancel_unused(&self.view.program.image, cx);
    }

    fn panel_name(&self) -> &'static str {
        "kirin.program"
    }
    fn dump(&self, _: &App) -> PanelState {
        let mut state = PanelState::new("kirin.program");
        state.info = PanelInfo::panel(
            serde_json::json!({"version":1,"id":self.id,"image":self.view.program.image,"source":self.source,"navigation":self.snapshot()}),
        );
        state
    }
}
impl Panel for ProgramPanel {
    fn title(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::dock_skin::panel_title(self.view.program.name.clone(), "", cx)
    }
}
impl Render for ProgramPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.refresh_decoding(window, cx);
        self.publish(false, cx);
        let selected = self.selected_address();
        let listing = self.view.listing.clone();
        let references = self.view.references.clone();
        let knowledge = crate::knowledge_ui::snapshot(&self.view.program.image, cx);
        let program = self.view.program.clone();
        let address_width = if program
            .regions
            .iter()
            .any(|region| region.end().unwrap_or(region.start) > u32::MAX as u64)
        {
            128.
        } else {
            72.
        };
        let preferences = crate::preferences_ui::values(cx);
        let weak = cx.entity().downgrade();
        let mode = self.view.navigation.current.presentation;
        let function = self.view.program.function_at(selected);
        let function_available = function.is_some_and(|f| !f.blocks.is_empty());
        let breadcrumb = function
            .map(|f| {
                kirin_application::symbols::name(&program, knowledge.as_deref(), f.start)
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
                    .font_family("Noto Sans Mono")
                    .text_color(cx.theme().muted_foreground)
                    .child(breadcrumb),
            )
            .when(
                panel_hub::hub(cx)
                    .read(cx)
                    .decoding
                    .contains(&program.image),
                |toolbar| toolbar.child(gpui_kit::component::spinner::Spinner::new().small()),
            )
            .when(!self.notes.is_empty(), |toolbar| {
                let notes = self.notes.clone();
                let count = notes.len();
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
                                    div()
                                        .id("analysis-notes-list")
                                        .text_sm()
                                        .max_h(px((f32::from(window.viewport_size().height)
                                            - 180.)
                                            .clamp(96., 320.)))
                                        .overflow_y_scroll()
                                        .children(
                                            notes
                                                .iter()
                                                .map(|note| div().py_1().child(note.clone())),
                                        ),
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
                    .child(Tab::new().label("Linear").aria_label("Linear assembly"))
                    .child(
                        Tab::new()
                            .label("Graph")
                            .aria_label("Function control-flow graph")
                            .disabled(function.is_none_or(|f| f.blocks.is_empty()))
                            .tooltip(move |window, cx| {
                                Tooltip::new(if function_available {
                                    "Show this function’s control flow"
                                } else {
                                    "No decoded control flow at this location"
                                })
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
            let content_width = self.linear_width(cx);
            let scale = self.linear_scale();
            let row_height = self.linear_row_height();
            let font_size = cx.theme().font_size * scale;
            // Leave a viewport of non-semantic space below the last row so a
            // navigation target can reach the top even in a short listing.
            let trailing_rows =
                (f32::from(window.viewport_size().height) / row_height).ceil() as usize;
            let selection = self.listing_selection.clone();
            let selection_scroll = self.scroll.clone();
            let list = uniform_list(
                "assembly",
                (self.view.listing.len() as usize).saturating_add(trailing_rows),
                move |range, _, cx| {
                    range
                        .map(|index| {
                            let Some(row) = listing.row(index as u64) else {
                                return div()
                                    .id(index)
                                    .h(px(row_height))
                                    .w_full()
                                    .into_any_element();
                            };
                            let selection_parts = kirin_application::linear::selection_parts(
                                &program,
                                &row,
                                knowledge.as_deref(),
                                preferences.linear_comments,
                            );
                            let address = row.address();
                            let byte_count = row.byte_len();
                            let raw = matches!(&row, Row::Undefined { .. });
                            let byte_limit = if raw { 16 } else { BYTE_PREVIEW_BYTES };
                            let bytes = kirin_application::bytes::row(
                                &program,
                                address,
                                byte_count.min(byte_limit),
                            );
                            let mut byte_text = bytes.hex;
                            if byte_count > byte_limit {
                                byte_text.push_str(" …");
                            }
                            let effective_name = kirin_application::symbols::name(
                                &program,
                                knowledge.as_deref(),
                                address,
                            );
                            let inline_label = kirin_application::symbols::user_name(
                                &program,
                                knowledge.as_deref(),
                                address,
                            )
                            .filter(|_| !matches!(&row, Row::Function { .. } | Row::Data { .. }))
                            .filter(|_| {
                                !program
                                    .functions
                                    .iter()
                                    .any(|function| function.start == address)
                            })
                            .map(str::to_owned);
                            let syntax = match &row {
                                Row::Instruction {
                                    mnemonic,
                                    operands,
                                    target,
                                    ..
                                } => Some(kirin_application::assembly::instruction(
                                    &program.architecture,
                                    mnemonic,
                                    &kirin_application::symbols::operands(
                                        &program,
                                        knowledge.as_deref(),
                                        operands,
                                        *target,
                                    ),
                                    true,
                                )),
                                Row::Function { name, .. } => {
                                    Some(kirin_application::assembly::label(
                                        effective_name.unwrap_or(name),
                                    ))
                                }
                                Row::Data {
                                    label,
                                    display,
                                    target,
                                    ..
                                } => Some(kirin_application::assembly::data(
                                    effective_name.unwrap_or(label),
                                    &kirin_application::linear::data_text(
                                        &program,
                                        knowledge.as_deref(),
                                        display,
                                        *target,
                                    ),
                                )),
                                _ => None,
                            };
                            let heading = matches!(&row, Row::Function { .. });
                            let muted =
                                matches!(&row, Row::Undefined { .. } | Row::Unmapped { .. });
                            let reference_count = references.incoming(address).len();
                            let show_reference_count = reference_count > 0
                                && (heading
                                    || !program
                                        .functions
                                        .iter()
                                        .any(|function| function.start == address));
                            let reference_view = weak.clone();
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
                                        "unclassified".to_owned()
                                    } else {
                                        format!(
                                            "{} of {} bytes unavailable",
                                            bytes.unavailable,
                                            end - start
                                        )
                                    };
                                    (format!("│{:<16}│  {status}", bytes.ascii), None, true)
                                }
                                Row::Unmapped { start, end } => (
                                    format!("Unmapped to 0x{end:x} ({} bytes)", end - start),
                                    None,
                                    false,
                                ),
                            };
                            let annotation = selection_parts[2].clone().unwrap_or_default();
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
                                .px_3()
                                .font_family(cx.theme().font_family.clone())
                                .text_size(font_size * 0.875)
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .when(muted, |row| row.text_color(cx.theme().muted_foreground))
                                .when(heading, |row| {
                                    row.font_weight(FontWeight::SEMIBOLD)
                                        .bg(cx.theme().secondary)
                                        .border_t_1()
                                        .border_color(cx.theme().border)
                                })
                                .when(
                                    selectable && !heading && selected_range.contains(address),
                                    |row| row.bg(cx.theme().selection),
                                )
                                .child(
                                    div()
                                        .font_family("Noto Sans Mono")
                                        .w(px(address_width * scale))
                                        .flex_shrink_0()
                                        .text_color(cx.theme().muted_foreground.opacity(0.65))
                                        .child(format!("{address:08x}"))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            move |event, window, cx| {
                                                if event.click_count == 2 && selectable {
                                                    let _ = address_view.update(cx, |panel, cx| {
                                                        panel.follow_at(address, window, cx)
                                                    });
                                                    cx.stop_propagation();
                                                }
                                            },
                                        ),
                                )
                                .when(preferences.linear_bytes || raw, |row| {
                                    row.child(
                                        div()
                                            .font_family("Noto Sans Mono")
                                            .w(px(
                                                if raw { 360. } else { BYTE_PREVIEW_WIDTH } * scale
                                            ))
                                            .flex_shrink_0()
                                            .text_size(font_size * 0.75)
                                            .text_color(cx.theme().muted_foreground)
                                            .child(if heading {
                                                "FUNCTION".to_owned()
                                            } else {
                                                byte_text
                                            }),
                                    )
                                })
                                .child(
                                    div()
                                        .font_family("Noto Sans Mono")
                                        .min_w_0()
                                        .flex_1()
                                        .flex()
                                        .gap_4()
                                        .when_some(inline_label, |body, label| {
                                            let line = kirin_application::assembly::label(&label);
                                            let styles =
                                                crate::assembly_style::highlights(&line, cx);
                                            body.child(selection.text(
                                                index as u64 * 3,
                                                selection_parts[0].clone().unwrap_or(line.text),
                                                styles,
                                                selection_scroll.clone(),
                                                cx,
                                            ))
                                        })
                                        .child({
                                            let links = syntax.as_ref().and_then(|line| {
                                                let instruction = program
                                                    .instructions
                                                    .binary_search_by_key(&address, |instruction| {
                                                        instruction.address
                                                    })
                                                    .ok()
                                                    .map(|index| &program.instructions[index])?;
                                                if heading {
                                                    return None;
                                                }
                                                let ranges =
                                                    kirin_application::symbols::reference_ranges(
                                                        &program,
                                                        knowledge.as_deref(),
                                                        instruction,
                                                        line,
                                                    );
                                                if ranges.is_empty() {
                                                    return None;
                                                }
                                                let view = weak.clone();
                                                Some(crate::listing_selection::Links {
                                                    ranges,
                                                    follow: std::rc::Rc::new(
                                                        move |target, window, cx| {
                                                            let _ = view.update(cx, |panel, cx| {
                                                                window.focus(&panel.focus, cx);
                                                                panel.navigate(target, cx);
                                                            });
                                                        },
                                                    ),
                                                })
                                            });
                                            let (text, styles) = match syntax {
                                                Some(line) => {
                                                    let styles = crate::assembly_style::highlights(
                                                        &line, cx,
                                                    );
                                                    (line.text, styles)
                                                }
                                                None => (text, vec![]),
                                            };
                                            selection.linked_text(
                                                index as u64 * 3 + 1,
                                                selection_parts[1].clone().unwrap_or(text),
                                                styles,
                                                selection_scroll.clone(),
                                                links,
                                                cx,
                                            )
                                        })
                                        .when(show_reference_count, |body| {
                                            body.child(
                                                Button::new(("listing-xrefs", index))
                                                    .xsmall()
                                                    .ghost()
                                                    .label(format!("Xrefs ({reference_count})"))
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
                                            )
                                        })
                                        .when(!annotation.is_empty(), |body| {
                                            body.child(
                                                div()
                                                    .flex_shrink_0()
                                                    .font_weight(FontWeight::NORMAL)
                                                    .text_color(cx.theme().muted_foreground)
                                                    .child(
                                                        selection.text(
                                                            index as u64 * 3 + 2,
                                                            selection_parts[2]
                                                                .clone()
                                                                .unwrap_or(annotation),
                                                            vec![],
                                                            selection_scroll.clone(),
                                                            cx,
                                                        ),
                                                    ),
                                            )
                                        }),
                                )
                                .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                                    if heading {
                                        let _ = view.update(cx, |this, cx| {
                                            window.focus(&this.focus, cx);
                                            this.select_function(address, cx);
                                        });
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
                                    crate::program_menu::build(
                                        &menu_view, address, menu, window, cx,
                                    )
                                })
                                .into_any_element()
                        })
                        .collect::<Vec<_>>()
                },
            )
            .track_scroll(&self.scroll)
            .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
            .size_full();
            let view = cx.entity().downgrade();
            let bounds_view = view.clone();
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
                                move |bounds, _, cx| {
                                    let _ = bounds_view
                                        .update(cx, |this, _| this.linear_bounds = bounds);
                                },
                                |_, _, _, _| {},
                            )
                            .absolute()
                            .size_full(),
                        )
                        .child(self.listing_selection.retain(self.scroll.clone()))
                        .child(list)
                        .horizontal_scrollbar(&self.scroll)
                        .when(!preferences.linear_minimap, |body| {
                            body.vertical_scrollbar(&self.scroll)
                        })
                        .when(
                            self.linear_reveal_pending
                                || (self.linear_left_pending.get()
                                    && self.linear_width_key.is_some()
                                    && self.linear_width_task.is_none()),
                            |content| {
                                content.child(
                                    canvas(
                                        move |bounds, _, cx| {
                                            if bounds.size.height <= px(0.) {
                                                return;
                                            }
                                            let _ = view.update(cx, |this, cx| {
                                                if this.linear_left_pending.get()
                                                    && this.linear_width_task.is_none()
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
                                                    this.restore_scroll();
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
            .on_action(cx.listener(|this, _: &CopySelection, window, cx| {
                let knowledge = crate::knowledge_ui::snapshot(&this.view.program.image, cx);
                let comments = this.listing_selection_key.as_ref().is_none_or(|key| key.3);
                match this.listing_selection.copy_text(|order| {
                    let row = this.view.listing.row(order / 3)?;
                    kirin_application::linear::selection_parts(&this.view.program, &row, knowledge.as_deref(), comments)[(order % 3) as usize].clone()
                }, cx) {
                    Ok(Some(text)) if !text.is_empty() => {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                        return;
                    }
                    Err(()) => {
                        window.push_notification("Selection is too large to copy. Select at most 4,096 listing rows and 1 MiB of text.", cx);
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
                    let knowledge = crate::knowledge_ui::snapshot(&this.view.program.image, cx);
                    kirin_application::listing_copy::selected_rows(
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
                    window.push_notification("Selection is too large to copy. Select at most 4,096 listing rows and 1 MiB of text.", cx);
                }
            }))
            .on_action(cx.listener(|this, _: &crate::commands::InvokeCommand, _, cx| {
                // Keyboard commands originate here; menus/palette share the same
                // workspace executor. Preserve the focused program as their target.
                this.publish(true, cx);
                cx.propagate();
            }))
            .on_action(cx.listener(|this, _: &ExtendNext, _, cx| this.extend_step(true, cx)))
            .on_action(cx.listener(|this, _: &ExtendPrevious, _, cx| this.extend_step(false, cx)))
            .on_action(cx.listener(|this, _: &NextInstruction, _, cx| this.step(1, cx)))
            .on_action(cx.listener(|this, _: &PreviousInstruction, _, cx| this.step(-1, cx)))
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
                    .flex_shrink_0()
                    .child(toolbar),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(content),
            )
    }
}

fn linear_row_height_for_scale(scale: f32) -> f32 {
    (24. * scale).round().max(1.)
}

/// Return the current top, next top, and selection edge in pixel-aligned rows.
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

    #[test]
    fn zoomed_deep_listing_moves_in_the_drag_direction() {
        // 120% zoom requests 28.8px, but the list lays out rows at 29px.
        // Dividing by 28.8 would turn an upward drag into a forward jump.
        let row_height = linear_row_height_for_scale(1.2);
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
