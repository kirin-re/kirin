//! Rendering and mouse and keyboard handling for the control-flow graph view.

use super::ProgramPanel;
use crate::widgets::form_popover;
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    component::{
        ActiveTheme, Disableable, Sizable,
        button::{Button, ButtonVariants},
        menu::ContextMenuExt,
        toolbar::Toolbar,
    },
    *,
};
use kirin_app::keybindings::COMMAND_KEY;
use kirin_app::program_view::graph::{BLOCK_HEADER_HEIGHT, Graph, Hit, INSTRUCTION_HEIGHT};
use std::sync::Arc;

/// Cache key identifying the laid-out graph of a function in a program and knowledge snapshot.
///
/// The weak anchors keep the snapshot allocation addresses from being reused while the key is
/// cached.
#[derive(Clone)]
pub(super) struct GraphKey {
    start: u64,
    program: std::sync::Weak<kirin_core::program::Program>,
    knowledge: Option<std::sync::Weak<kirin_app::knowledge::Knowledge>>,
}
impl GraphKey {
    fn new(
        start: u64,
        program: &Arc<kirin_core::program::Program>,
        knowledge: Option<&Arc<kirin_app::knowledge::Knowledge>>,
    ) -> Self {
        Self {
            start,
            program: Arc::downgrade(program),
            knowledge: knowledge.map(Arc::downgrade),
        }
    }
}
impl PartialEq for GraphKey {
    fn eq(&self, other: &Self) -> bool {
        self.start == other.start
            && self.program.ptr_eq(&other.program)
            && match (&self.knowledge, &other.knowledge) {
                (None, None) => true,
                (Some(a), Some(b)) => a.ptr_eq(b),
                _ => false,
            }
    }
}

#[derive(Clone, Copy)]
pub(super) enum CameraAction {
    Center,
    Reveal,
}

pub(super) struct Overview {
    visible: bool,
    position: Option<[f32; 2]>,
    bounds: Bounds<Pixels>,
    drag: Option<(Point<Pixels>, [f32; 2])>,
    navigating: bool,
}
impl Default for Overview {
    fn default() -> Self {
        Self {
            visible: true,
            position: None,
            bounds: Bounds::default(),
            drag: None,
            navigating: false,
        }
    }
}
const OVERVIEW_SIZE: [f32; 2] = [
    kirin_app::program_view::graph::overview::WIDTH as f32 + 16.,
    kirin_app::program_view::graph::overview::HEIGHT as f32 + 16. + OVERVIEW_HEADER,
];
const OVERVIEW_HEADER: f32 = 24.;

/// Zoom below which blocks are drawn as outlines with bars in place of their text.
///
/// At this zoom the text is under about 4 pixels high. Unreadable text costs as much to build,
/// lay out and shape as readable text.
const DETAIL_SCALE: f32 = 0.3;

/// Layout width of a single monospace character at 14 pixels.
const CHARACTER_WIDTH: f32 = 8.5;

impl ProgramPanel {
    /// Returns the top-left corner of the overview in a surface of `dimensions`.
    fn overview_position(&self, dimensions: [f32; 2]) -> [f32; 2] {
        let position = self.graph_overview.position.unwrap_or([
            dimensions[0] - OVERVIEW_SIZE[0] - 12.,
            dimensions[1] - OVERVIEW_SIZE[1] - 12.,
        ]);
        [
            position[0].clamp(8., (dimensions[0] - OVERVIEW_SIZE[0] - 8.).max(8.)),
            position[1].clamp(8., (dimensions[1] - OVERVIEW_SIZE[1] - 8.).max(8.)),
        ]
    }

    /// Returns the camera center and zoom that fit the whole graph in the surface.
    ///
    /// If the overview is shown and would cover the graph, the graph is fitted into the free
    /// area above, below, left or right of the overview that allows the largest zoom.
    fn fit(&self, graph: &Graph, dimensions: [f32; 2]) -> ([f32; 2], f32) {
        let whole = graph.fit(dimensions);

        if !self.graph_overview.visible {
            return whole;
        }
        let [x, y] = self.overview_position(dimensions);
        let [right, bottom] = [x + OVERVIEW_SIZE[0], y + OVERVIEW_SIZE[1]];
        let covers = |(center, scale): ([f32; 2], f32)| {
            let left = (0. - center[0]) * scale + dimensions[0] / 2.;
            let top = (0. - center[1]) * scale + dimensions[1] / 2.;
            let (width, height) = (graph.size[0] * scale, graph.size[1] * scale);
            left < right && x < left + width && top < bottom && y < top + height
        };

        if !covers(whole) {
            return whole;
        }
        [
            [0., 0., x, dimensions[1]],
            [right, 0., dimensions[0] - right, dimensions[1]],
            [0., 0., dimensions[0], y],
            [0., bottom, dimensions[0], dimensions[1] - bottom],
        ]
        .into_iter()
        .filter(|area| area[2] > 0. && area[3] > 0.)
        .map(|area| graph.fit_within(dimensions, area))
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .unwrap_or(whole)
    }

    fn navigate_graph_overview(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(graph) = &self.graph else {
            return;
        };
        let map_scale = ((OVERVIEW_SIZE[0] - 16.) / graph.size[0])
            .min((OVERVIEW_SIZE[1] - OVERVIEW_HEADER - 16.) / graph.size[1]);
        let local = position - self.graph_overview.bounds.origin - point(px(8.), px(8.));
        self.view.navigation.current.viewport.graph_center = [
            (f32::from(local.x) / map_scale).clamp(0., graph.size[0]),
            (f32::from(local.y) / map_scale).clamp(0., graph.size[1]),
        ];
        self.graph_changed(cx);
    }

    /// Returns the graph point shown at the center of the surface, and the zoom.
    fn graph_camera(&self) -> ([f32; 2], f32) {
        let viewport = &self.view.navigation.current.viewport;
        let scale = if viewport.graph_scale.is_finite() {
            viewport.graph_scale.clamp(0.15, 3.)
        } else {
            1.
        };
        (viewport.graph_center, scale)
    }

    /// Returns the block index and the part of the block under a window position.
    ///
    /// Returns `None` if the overview covers the position.
    fn graph_hit(&self, position: Point<Pixels>) -> Option<(usize, Hit)> {
        let graph = self.graph.as_ref()?;
        if self.graph_overview.visible && self.graph_overview_frame().contains(&position) {
            return None;
        }
        let (center, scale) = self.graph_camera();
        let local = position - self.graph_bounds.center();
        graph.hit([
            f32::from(local.x) / scale + center[0],
            f32::from(local.y) / scale + center[1],
        ])
    }

    /// Returns the bounds of the overview in the window, including its header.
    fn graph_overview_frame(&self) -> Bounds<Pixels> {
        let dimensions = [
            f32::from(self.graph_bounds.size.width),
            f32::from(self.graph_bounds.size.height),
        ];
        let [x, y] = self.overview_position(dimensions);
        Bounds::new(
            self.graph_bounds.origin + point(px(x), px(y)),
            size(px(OVERVIEW_SIZE[0]), px(OVERVIEW_SIZE[1])),
        )
    }

    /// Returns the address that a graph row stands for.
    ///
    /// An instruction row gives its instruction address, and the function comment row gives
    /// the function start. Block headers have no address.
    fn graph_row_address(&self, node: usize, hit: Hit) -> Option<u64> {
        let node = &self.graph.as_ref()?.nodes[node];

        match hit {
            Hit::Header => None,
            Hit::Comment => Some(node.start),
            Hit::Line(line) => Some(self.view.program.instructions[node.lines[line].index].address),
        }
    }

    /// Handles a left press on the graph.
    ///
    /// A heading selects its block. A row selects its instruction, and Shift extends the
    /// selection instead.
    fn graph_pressed(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((node, hit)) = self.graph_hit(event.position) else {
            return;
        };
        window.focus(&self.focus, cx);

        if hit == Hit::Header {
            if let Some(start) = self.graph.as_ref().map(|graph| graph.nodes[node].start) {
                self.select_block(start, cx);
            }
            return;
        }
        let Some(address) = self
            .graph_row_address(node, hit)
            .filter(|_| hit != Hit::Comment)
        else {
            return;
        };
        self.graph_row_drag = Some(event.position);

        if event.modifiers.shift {
            self.extend_selection(address, cx);
        } else {
            self.select_address(address, cx);
        }
    }

    /// Extends the selection over rows dragged across, like the linear listing.
    ///
    /// The drag only selects within the block where it started. An address range that reached
    /// another block would also select every block laid out between them.
    fn graph_row_dragged(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if !self
            .graph_row_drag
            .is_some_and(|start| (event.position.y - start.y).abs() > px(3.))
        {
            return;
        }
        let Some((node, hit @ Hit::Line(_))) = self.graph_hit(event.position) else {
            return;
        };
        let Some(address) = self.graph_row_address(node, hit) else {
            return;
        };
        let Some(block) = self
            .graph
            .as_ref()
            .map(|graph| graph.nodes[node].start..graph.nodes[node].end)
        else {
            return;
        };
        let anchor = self
            .selection_anchor
            .map_or(self.view.selected_address(), |(anchor, _)| anchor);
        if block.contains(&anchor)
            && self
                .selection_anchor
                .is_none_or(|(_, head)| head != address)
        {
            self.extend_selection(address, cx);
        }
    }

    //
    // MARK: Layout
    //
    pub(super) fn ensure_graph(&mut self, cx: &mut Context<Self>) -> Option<Arc<Graph>> {
        let Some(function) = self.view.program.function_at(self.view.selected_address()) else {
            self.graph = None;
            self.graph_key = None;
            self.graph_camera_pending = None;
            return None;
        };
        let knowledge = crate::project::knowledge::snapshot(&self.view.program.image, cx);
        let key = GraphKey::new(function.start, &self.view.program, knowledge.as_ref());

        if self.graph_key.as_ref() != Some(&key) {
            self.graph_selection = Default::default();
            self.graph = None;
            self.graph_key = Some(key.clone());
            self.graph_camera_pending = None;
        }

        // Dropping a task cannot interrupt synchronous layout once it has started. Keep one
        // worker per panel, and let the next render start the newest request.
        if self.graph.is_none() && self.graph_task.is_none() {
            let program = self.view.program.clone();
            let start = key.start;
            let work = cx.background_executor().spawn(async move {
                // The immutable program owns the function for the lifetime of this job.
                let function = program.function_at(start).expect("requested function");
                let graph = Arc::new(Graph::layout_with_knowledge(
                    &program,
                    function,
                    knowledge.as_deref(),
                ));
                crate::retire::retire([graph.clone() as _]);
                graph
            });
            self.graph_task = Some(cx.spawn(async move |this, cx| {
                let graph = work.await;
                let _ = this.update(cx, |this, cx| {
                    let knowledge =
                        crate::project::knowledge::snapshot(&this.view.program.image, cx);
                    let current = this
                        .view
                        .program
                        .function_at(this.view.selected_address())
                        .map(|function| {
                            GraphKey::new(function.start, &this.view.program, knowledge.as_ref())
                        });
                    this.graph_task = None;

                    if this.graph_key.as_ref() != Some(&key) || current.as_ref() != Some(&key) {
                        cx.notify();
                        return;
                    }
                    this.graph = Some(graph);
                    let camera = this.graph_camera_pending.take();

                    if this.view.navigation.current.presentation
                        == kirin_app::navigation::Presentation::Graph
                    {
                        match camera {
                            Some(CameraAction::Center) => this.center_graph(cx),
                            Some(CameraAction::Reveal) => this.reveal_graph_selection(cx),
                            None => {}
                        }
                    }
                    this.graph_changed(cx);
                });
            }));
        }
        self.graph.clone()
    }
    pub(super) fn center_graph(&mut self, cx: &mut Context<Self>) {
        if let Some(graph) = self.ensure_graph(cx) {
            if let Some(node) = graph.node_at(self.view.selected_address()) {
                self.view.navigation.current.viewport.graph_center = node.center();
                self.view.navigation.current.viewport.graph_function =
                    self.graph_key.as_ref().map(|key| key.start);
            }
        } else if self.graph_task.is_some() {
            self.graph_camera_pending = Some(CameraAction::Center);
        }
    }
    pub(super) fn reveal_graph_selection(&mut self, cx: &mut Context<Self>) {
        if let Some(graph) = self.ensure_graph(cx) {
            let address = self.view.selected_address();
            let viewport = &mut self.view.navigation.current.viewport;
            viewport.graph_center = graph.reveal_instruction(
                &self.view.program,
                address,
                viewport.graph_center,
                viewport.graph_scale,
                [
                    f32::from(self.graph_bounds.size.width),
                    f32::from(self.graph_bounds.size.height),
                ],
            );
            viewport.graph_function = self.graph_key.as_ref().map(|key| key.start);
        } else if self.graph_task.is_some() {
            self.graph_camera_pending = Some(CameraAction::Reveal);
        }
    }

    /// Scales the graph by `factor`, keeping the point under `position` still.
    fn zoom_graph_at(&mut self, factor: f32, position: Point<Pixels>, cx: &mut Context<Self>) {
        let viewport = &mut self.view.navigation.current.viewport;
        let previous_scale = viewport.graph_scale;
        viewport.graph_scale = (previous_scale * factor).clamp(0.15, 3.);
        let anchor = position - self.graph_bounds.center();
        viewport.graph_center[0] +=
            f32::from(anchor.x) * (1. / previous_scale - 1. / viewport.graph_scale);
        viewport.graph_center[1] +=
            f32::from(anchor.y) * (1. / previous_scale - 1. / viewport.graph_scale);
        self.graph_changed(cx);
    }

    /// Redraws this view after a camera move and saves the camera with the session.
    ///
    /// Nothing else shows the camera, so the hub is not notified. Notifying it would redraw
    /// every panel and the workspace menus at every step of a pan or zoom.
    pub(super) fn graph_changed(&mut self, cx: &mut Context<Self>) {
        crate::workspace::workspaces::save_session(cx);
        cx.notify();
    }

    //
    // MARK: Render
    //
    pub(super) fn render_graph(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(graph) = self.ensure_graph(cx) else {
            return if self.graph_key.is_some() && self.graph_task.is_some() {
                crate::widgets::panel_state::loading("Laying out control flow…", None)
                    .into_any_element()
            } else {
                crate::widgets::panel_state::empty(
                    IconName::Network,
                    crate::widgets::panel_state::Tone::Neutral,
                    "No control-flow graph here",
                    Some("Select an address inside a function to see its graph.".into()),
                    cx,
                )
                .into_any_element()
            };
        };

        if self.view.navigation.current.viewport.graph_center == [0., 0.] {
            self.center_graph(cx);
        }
        self.view.navigation.current.viewport.graph_function =
            self.graph_key.as_ref().map(|key| key.start);
        let (center, scale) = self.graph_camera();
        let detailed = scale >= DETAIL_SCALE;
        let dimensions = [
            f32::from(self.graph_bounds.size.width),
            f32::from(self.graph_bounds.size.height),
        ];
        let project = move |p: [f32; 2]| {
            [
                (p[0] - center[0]) * scale + dimensions[0] / 2.,
                (p[1] - center[1]) * scale + dimensions[1] / 2.,
            ]
        };

        // Screen-space margin includes edge labels, arrowheads and rounding.
        let low = std::array::from_fn(|axis| center[axis] - (dimensions[axis] / 2. + 40.) / scale);
        let high = std::array::from_fn(|axis| center[axis] + (dimensions[axis] / 2. + 40.) / scale);
        let visible_nodes = graph.visible_nodes(low, high);
        let visible_edges = graph.visible_edges(low, high);
        let painted_edges = visible_edges.clone();
        let address_digits = graph.address_digits;

        // Blocks and their rows are placed on whole device pixels from the same projected
        // layout coordinates. Rows then tile their block exactly at any zoom and display
        // scale, rather than each row rounding on its own.
        let device = window.scale_factor().max(f32::EPSILON);
        let snap = move |v: f32| snap_to_device(v, device);
        let border = cx.theme().border;
        let selection = cx.theme().selection;
        let muted = cx.theme().muted_foreground;
        let positive = cx.theme().success;
        let negative = cx.theme().danger;
        let backdrop = cx.theme().background;
        let selected_node = graph.node_at(self.view.selected_address());
        let selected_block = selected_node.map(|node| node.start);
        let overview_position = self.overview_position(dimensions);

        // Below DETAIL_SCALE, blocks are painted on the canvas (`sketch`). At or above it,
        // they are elements (`blocks`).
        let mut blocks = Vec::new();
        let mut sketch = Vec::new();
        let mut drawn = std::collections::HashSet::new();

        // Row of the sketch that holds the cursor, where forms open while the graph is zoomed out.
        let mut sketch_cursor: Option<Bounds<Pixels>> = None;
        let theme = cx.theme();
        let palette = Palette {
            text: theme.foreground.opacity(0.5),
            address: muted.opacity(0.4),
            selected_address: theme.primary.opacity(0.8),
            label: crate::widgets::assembly_style::style(
                kirin_app::program_view::assembly::Kind::Symbol,
                cx,
            )
            .and_then(|style| style.color)
            .unwrap_or(theme.foreground)
            .opacity(0.5),
            comment: crate::widgets::assembly_style::style(
                kirin_app::program_view::assembly::Kind::Comment,
                cx,
            )
            .and_then(|style| style.color)
            .unwrap_or(muted)
            .opacity(0.5),
            kinds: KINDS.map(|kind| {
                crate::widgets::assembly_style::style(kind, cx)
                    .and_then(|style| style.color)
                    .map(|color| color.opacity(0.5))
            }),
        };

        for index in visible_nodes {
            let node = &graph.nodes[index];
            let p = project(node.origin);

            if p[0] > dimensions[0]
                || p[1] > dimensions[1]
                || p[0] + node.size[0] * scale < 0.
                || p[1] + node.size[1] * scale < 0.
            {
                continue;
            }
            let (left, top) = (snap(p[0]), snap(p[1]));
            let right = snap(p[0] + node.size[0] * scale);
            let bottom = snap(p[1] + node.size[1] * scale);

            // Places a row from layout y0 to y1, relative to the top edge of the block.
            let slot = move |y0: f32, y1: f32| {
                let (a, b) = (snap(p[1] + y0 * scale), snap(p[1] + y1 * scale));
                (a - top, b - a)
            };
            let block_border = if selected_block == Some(node.start) {
                cx.theme().primary.opacity(0.65)
            } else {
                border
            };

            // Include two screen pixels for device rounding at the boundary.
            let lines =
                node.visible_lines((-p[1] - 2.) / scale, (dimensions[1] - p[1] + 2.) / scale);
            let at_cursor = |instruction: &kirin_core::program::Instruction| {
                self.view
                    .selected_address()
                    .checked_sub(instruction.address)
                    .is_some_and(|offset| offset < instruction.bytes.len() as u64)
            };
            let selected = |instruction: &kirin_core::program::Instruction| {
                self.view.selection_contains(instruction.address) || at_cursor(instruction)
            };

            if !detailed {
                let frame =
                    Bounds::from_corners(point(px(left), px(top)), point(px(right), px(bottom)));
                let row = |(y, height): (f32, f32)| {
                    Bounds::new(
                        point(px(left), px(top + y)),
                        size(px(right - left), px(height)),
                    )
                };

                // Returns the bar that stands for `columns` characters of text starting at
                // `column` in a row.
                let bar = |row: Bounds<Pixels>, column: f32, columns: f32| {
                    let height = (f32::from(row.size.height) * 0.3).max(1.);
                    Bounds::new(
                        point(
                            px(left + (8. + column * CHARACTER_WIDTH) * scale),
                            row.origin.y + (row.size.height - px(height)) / 2.,
                        ),
                        size(px((columns * CHARACTER_WIDTH * scale).max(1.)), px(height)),
                    )
                };
                sketch.push(Mark::Fill(frame, cx.theme().background));
                let header = row(slot(0., BLOCK_HEADER_HEIGHT));
                sketch.push(Mark::Fill(header, cx.theme().muted.opacity(0.5)));

                // Heading text is 12 pixels high, while row text is 14 pixels.
                sketch.push(Mark::Fill(
                    bar(header, 0., node.title.chars().count() as f32 * 12. / 14.),
                    muted.opacity(0.35),
                ));

                if let Some(comment) = &node.function_comment {
                    let row = row(slot(
                        BLOCK_HEADER_HEIGHT,
                        BLOCK_HEADER_HEIGHT + INSTRUCTION_HEIGHT,
                    ));
                    sketch.push(Mark::Fill(
                        bar(row, 0., comment.chars().count() as f32),
                        palette.comment,
                    ));
                }
                let text_column = address_digits as f32 + 12. / CHARACTER_WIDTH;

                for line in lines {
                    let instruction = &self.view.program.instructions[line.index];

                    if let Some(label) = &line.label {
                        let row = row(slot(line.offset - INSTRUCTION_HEIGHT, line.offset));
                        sketch.push(Mark::Fill(
                            bar(row, 0., label.chars().count() as f32 + 1.),
                            palette.label,
                        ));
                    }
                    let row = row(slot(line.offset, line.offset + INSTRUCTION_HEIGHT));
                    let selected = selected(instruction);

                    if at_cursor(instruction) {
                        sketch_cursor = Some(row);
                    }

                    if selected {
                        sketch.push(Mark::Fill(row, selection));
                    }
                    sketch.push(Mark::Fill(
                        bar(row, 0., address_digits as f32),
                        if selected {
                            palette.selected_address
                        } else {
                            palette.address
                        },
                    ));

                    for (columns, kind) in words(&line.assembly) {
                        let color = kind
                            .and_then(|kind| palette.kinds[kind as usize])
                            .unwrap_or(palette.text);
                        sketch.push(Mark::Fill(
                            bar(
                                row,
                                text_column + columns.start as f32,
                                columns.len() as f32,
                            ),
                            color,
                        ));
                    }
                }
                sketch.push(Mark::Line(
                    Bounds::new(
                        point(px(left), header.bottom() - px(1. / device)),
                        size(px(right - left), px(1. / device)),
                    ),
                    border,
                ));
                sketch.push(Mark::Border(frame, block_border));
                continue;
            }
            let mut body = div()
                .absolute()
                .left(px(left))
                .top(px(top))
                .w(px(right - left))
                .h(px(bottom - top))
                .overflow_hidden()
                .rounded_sm()
                .bg(cx.theme().background)
                .font_family(cx.theme().mono_font_family.clone())
                .text_size(px(14. * scale))
                .child(
                    at(div(), slot(0., BLOCK_HEADER_HEIGHT))
                        .px(px(8. * scale))
                        .flex()
                        .items_center()
                        .bg(cx.theme().muted.opacity(0.5))
                        .border_b_1()
                        .border_color(border)
                        .text_size(px(12. * scale))
                        .text_color(cx.theme().muted_foreground)
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(node.title.clone()),
                );
            if let Some(comment) = &node.function_comment {
                body = body.child(
                    at(
                        div(),
                        slot(
                            BLOCK_HEADER_HEIGHT,
                            BLOCK_HEADER_HEIGHT + INSTRUCTION_HEIGHT,
                        ),
                    )
                    .px(px(8. * scale))
                    .text_color(cx.theme().muted_foreground)
                    .child(comment.clone()),
                );
            }
            for line in lines {
                let instruction = &self.view.program.instructions[line.index];
                let address = instruction.address;

                if let Some(label) = &line.label {
                    body = body.child(
                        at(div(), slot(line.offset - INSTRUCTION_HEIGHT, line.offset))
                            .px(px(8. * scale))
                            .child(crate::widgets::assembly_style::render(
                                kirin_app::program_view::assembly::label(label),
                                cx,
                            )),
                    );
                }
                let selected = selected(instruction);
                drawn.insert(address);
                body = body.child(
                    at(div(), slot(line.offset, line.offset + INSTRUCTION_HEIGHT))
                        .font_family(cx.theme().font_family.clone())
                        .px(px(8. * scale))
                        .when(selected, |row| row.bg(selection))
                        .flex()
                        .gap(px(12. * scale))
                        .child(
                            div()
                                .flex_shrink_0()
                                // The address of a selected row takes the accent color,
                                // matching the linear listing.
                                .text_color(if selected {
                                    cx.theme().primary
                                } else {
                                    cx.theme().muted_foreground.opacity(0.65)
                                })
                                .font_family(cx.theme().mono_font_family.clone())
                                .child(format!("{address:0address_digits$x}"))
                                // Forms open below the address of the cursor row.
                                .when(at_cursor(instruction), |cell| {
                                    cell.relative().child(form_popover::publisher(
                                        self.focus.clone(),
                                        form_popover::Anchor::Item,
                                    ))
                                })
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                                        if event.click_count == 2 {
                                            this.follow_at(address, window, cx);
                                            cx.stop_propagation();
                                        }
                                    }),
                                ),
                        )
                        .child(
                            div()
                                .font_family(cx.theme().mono_font_family.clone())
                                .child(self.graph_selection.linked_text(
                                    address,
                                    line.assembly.text.clone(),
                                    crate::widgets::assembly_style::highlights(&line.assembly, cx),
                                    (self.scroll.local.clone(), 0),
                                    (!line.links.is_empty()).then(|| {
                                        let view = cx.entity().downgrade();
                                        let hover_view = view.clone();
                                        super::listing_selection::Links {
                                            hover: Some(std::rc::Rc::new(
                                                move |target, rect: Bounds<Pixels>, window, cx| {
                                                    let _ = hover_view.update(cx, |panel, cx| {
                                                        panel.hover(
                                                            Some((
                                                                target,
                                                                super::hover::Kind::Target,
                                                                Some(rect),
                                                                point(rect.left(), rect.bottom()),
                                                            )),
                                                            window,
                                                            cx,
                                                        )
                                                    });
                                                },
                                            )),
                                            ranges: line.links.clone(),
                                            follow: std::rc::Rc::new(move |target, window, cx| {
                                                let _ = view.update(cx, |panel, cx| {
                                                    window.focus(&panel.focus, cx);
                                                    panel.navigate(target, cx);
                                                });
                                            }),
                                        }
                                    }),
                                    cx,
                                )),
                        ),
                );
            }

            // The border overlays the rows instead of taking layout space, because the block
            // heights from the layout do not include a border.
            body = body.child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded_sm()
                    .border_1()
                    .border_color(block_border),
            );
            blocks.push(body);
        }
        self.graph_selection.retain_drawn(&drawn, cx);
        let weak = cx.entity().downgrade();
        let drawing = graph.clone();
        let anchor_focus = self.focus.clone();
        let mut surface = div()
            .id("graph-surface")
            .relative()
            .size_full()
            .overflow_hidden()
            .child(
                canvas(
                    move |bounds, window, cx| {
                        if let Some(row) = sketch_cursor
                            && anchor_focus.contains_focused(window, cx)
                        {
                            form_popover::anchor(
                                form_popover::Anchor::Item(row + bounds.origin),
                                window,
                                cx,
                            );
                        }
                        let _ = weak.update(cx, |this, cx| {
                            if this.graph_fit_pending
                                && bounds.size.width > px(0.)
                                && bounds.size.height > px(0.)
                            {
                                this.graph_fit_pending = false;

                                if let Some(graph) = this.ensure_graph(cx) {
                                    let (center, scale) = this.fit(
                                        &graph,
                                        [
                                            f32::from(bounds.size.width),
                                            f32::from(bounds.size.height),
                                        ],
                                    );
                                    this.view.navigation.current.viewport.graph_center = center;
                                    this.view.navigation.current.viewport.graph_scale = scale;
                                    this.graph_changed(cx);
                                }
                            }
                            if this.graph_bounds != bounds {
                                this.graph_bounds = bounds;
                                cx.notify();
                            }
                        });
                    },
                    move |bounds, _, window, _| {
                        paint_edges(
                            &drawing,
                            &painted_edges,
                            &|edge: &kirin_app::program_view::graph::Edge| {
                                let active = selected_block == Some(edge.source)
                                    || selected_block == Some(edge.destination);
                                let color = match edge.label.as_str() {
                                    "true" => positive.opacity(if active { 0.8 } else { 0.45 }),
                                    "false" => negative.opacity(if active { 0.8 } else { 0.45 }),
                                    _ => muted.opacity(if active { 0.65 } else { 0.32 }),
                                };

                                // Blend to an opaque color so segments meeting at a corner
                                // or sharing a lane do not darken where they overlap.
                                (backdrop.blend(color), if active { 2. } else { 1. })
                            },
                            |p| {
                                let p = project(p);
                                bounds.origin + point(px(p[0]), px(p[1]))
                            },
                            (5. * scale).clamp(1.5, 5.),
                            device,
                            window,
                        );

                        for mark in &sketch {
                            match *mark {
                                Mark::Fill(rect, color) => window.paint_quad(
                                    fill(rect + bounds.origin, color).corner_radii(px(2.)),
                                ),
                                Mark::Line(rect, color) => {
                                    window.paint_quad(fill(rect + bounds.origin, color))
                                }
                                Mark::Border(rect, color) => window.paint_quad(
                                    outline(rect + bounds.origin, color, BorderStyle::Solid)
                                        .corner_radii(px(2.)),
                                ),
                            }
                        }
                    },
                )
                .absolute()
                .size_full(),
            )
            .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
                let delta = event.delta.pixel_delta(px(24.));
                let viewport = &mut this.view.navigation.current.viewport;

                if crate::keybindings::command_held(&event.modifiers) {
                    this.zoom_graph_at((f32::from(delta.y) * 0.002).exp(), event.position, cx);
                    cx.stop_propagation();
                    return;
                } else {
                    viewport.graph_center[0] -= f32::from(delta.x) / viewport.graph_scale;
                    viewport.graph_center[1] -= f32::from(delta.y) / viewport.graph_scale;
                }
                this.graph_changed(cx);
                cx.stop_propagation();
            }))
            .on_pinch(cx.listener(|this, event: &PinchEvent, _, cx| {
                if let Some(factor) = this.pinch.factor(event) {
                    this.zoom_graph_at(factor, event.position, cx);
                }
                cx.stop_propagation();
            }))
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    this.graph_drag = Some(event.position);
                    window.focus(&this.focus, cx);
                }),
            )
            .on_mouse_up(
                MouseButton::Middle,
                cx.listener(|this, _, _, _| this.graph_drag = None),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    this.graph_pressed(event, window, cx)
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| {
                    this.graph_row_drag = None;
                    this.graph_overview.drag = None;
                    this.graph_overview.navigating = false;
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                if event.pressed_button == Some(MouseButton::Left) {
                    if let Some((start, origin)) = this.graph_overview.drag {
                        let delta = event.position - start;
                        this.graph_overview.position = Some([
                            origin[0] + f32::from(delta.x),
                            origin[1] + f32::from(delta.y),
                        ]);
                        cx.notify();
                        return;
                    }
                    if this.graph_overview.navigating {
                        this.navigate_graph_overview(event.position, cx);
                        return;
                    }
                    this.graph_row_dragged(event, cx);
                } else {
                    this.graph_overview.drag = None;
                    this.graph_overview.navigating = false;
                    this.graph_row_drag = None;
                }
                if event.pressed_button != Some(MouseButton::Middle) {
                    this.graph_drag = None;
                    return;
                }
                if let Some(previous) = this.graph_drag.replace(event.position) {
                    let delta = event.position - previous;
                    let viewport = &mut this.view.navigation.current.viewport;
                    viewport.graph_center[0] -= f32::from(delta.x) / viewport.graph_scale;
                    viewport.graph_center[1] -= f32::from(delta.y) / viewport.graph_scale;
                    this.graph_changed(cx);
                }
            }))
            .children(blocks)
            .context_menu({
                // A single menu serves every row and finds the row under the pointer when it
                // opens. Headings, edges and empty space have no menu.
                let view = cx.entity().downgrade();
                move |menu, window, cx| {
                    let Some(address) = view.upgrade().and_then(|panel| {
                        let panel = panel.read(cx);
                        let (node, hit) = panel.graph_hit(window.mouse_position())?;
                        panel.graph_row_address(node, hit)
                    }) else {
                        return menu;
                    };
                    super::context_menu::build(&view, address, menu, window, cx)
                }
            });
        for index in visible_edges {
            let edge = &graph.edges[index];

            // At overview scales labels become larger than the blocks themselves.
            if scale < 0.55 {
                continue;
            }
            let p = project(edge.points[0]);

            if p[0] < -40. || p[0] > dimensions[0] || p[1] < -24. || p[1] > dimensions[1] {
                continue;
            }
            let address = edge.destination;
            surface = surface.child(
                Button::new(("graph-edge", index))
                    .xsmall()
                    .ghost()
                    .absolute()
                    .left(px(p[0]))
                    .top(px(p[1] + 4.))
                    .text_color(muted)
                    .label(match edge.label.as_str() {
                        "true" => "T",
                        "false" => "F",
                        _ => "↳",
                    })
                    .tooltip(format!("{} → 0x{:x}", edge.label, address))
                    .accessibility_label(format!("Follow {} edge to 0x{:x}", edge.label, address))
                    .on_click(cx.listener(move |this, _, _, cx| this.navigate(address, cx))),
            );
        }
        let map_size = OVERVIEW_SIZE;
        let map_graph = graph.clone();
        let map_scale = ((map_size[0] - 16.) / graph.size[0])
            .min((map_size[1] - OVERVIEW_HEADER - 16.) / graph.size[1]);
        let selected_overview = selected_node
            .map(|node| kirin_app::program_view::graph::overview::Rect::node(node, map_scale));
        let weak = cx.entity().downgrade();
        let minimap = div()
            .id("graph-minimap")
            .flex()
            .flex_col()
            .absolute()
            .left(px(overview_position[0]))
            .top(px(overview_position[1]))
            .overflow_hidden()
            .rounded_md()
            .w(px(map_size[0]))
            .h(px(map_size[1]))
            .border_1()
            .border_color(border)
            .bg(cx.theme().background.opacity(0.94))
            .child(
                div()
                    .id("graph-minimap-handle")
                    .flex_shrink_0()
                    .w_full()
                    .h(px(OVERVIEW_HEADER))
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_1()
                    .text_xs()
                    .text_color(muted)
                    .cursor_move()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                            this.graph_overview.drag = Some((event.position, overview_position));
                            cx.stop_propagation();
                        }),
                    )
                    .child("Overview")
                    .child(
                        Button::new("hide-graph-overview")
                            .xsmall()
                            .ghost()
                            .icon(IconName::Close)
                            .size(px(20.))
                            .flex_shrink_0()
                            .tooltip("Hide overview")
                            .accessibility_label("Hide overview")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.graph_overview.visible = false;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .id("graph-overview-map")
                    .overflow_hidden()
                    .h(px(map_size[1] - OVERVIEW_HEADER))
                    .w_full()
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, event: &MouseDownEvent, _, cx| {
                            this.graph_overview.navigating = true;
                            this.navigate_graph_overview(event.position, cx);
                            cx.stop_propagation();
                        }),
                    )
                    .child(
                        canvas(
                            move |bounds, _, cx| {
                                let _ =
                                    weak.update(cx, |this, _| this.graph_overview.bounds = bounds);
                            },
                            move |bounds, _, window, _| {
                                let origin = bounds.origin + point(px(8.), px(8.));

                                for (rect, color) in map_graph
                                    .overview
                                    .iter()
                                    .map(|rect| (rect, muted.opacity(0.3)))
                                    .chain(selected_overview.as_ref().map(|rect| (rect, selection)))
                                {
                                    window.paint_quad(fill(
                                        Bounds::new(
                                            origin + point(px(rect.origin[0]), px(rect.origin[1])),
                                            size(px(rect.size[0]), px(rect.size[1])),
                                        ),
                                        color,
                                    ));
                                }
                                let visible = Bounds::new(
                                    origin
                                        + point(
                                            px((center[0] - dimensions[0] / scale / 2.)
                                                * map_scale),
                                            px((center[1] - dimensions[1] / scale / 2.)
                                                * map_scale),
                                        ),
                                    size(
                                        px(dimensions[0] / scale * map_scale),
                                        px(dimensions[1] / scale * map_scale),
                                    ),
                                );
                                window.paint_quad(fill(visible, selection.opacity(0.2)));
                                window.paint_quad(outline(
                                    visible,
                                    muted.opacity(0.7),
                                    BorderStyle::Solid,
                                ));
                            },
                        )
                        .size_full(),
                    ),
            );
        if self.graph_overview.visible {
            surface = surface.child(minimap);
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                .key_context("ProgramControls")
                .on_mouse_up(MouseButton::Left, self.refocus_after_click(cx))
                .child(
                Toolbar::new(SharedString::from(format!("graph-toolbar-{}", cx.entity_id())))
                    .xsmall()
                    .flex_wrap()
                    .px_2()
                    .child(
                        Button::new("fit-graph")
                            .xsmall()
                            .ghost()
                            .label("Fit function").icon(IconName::Scan)
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(graph) = this.ensure_graph(cx) {
                                    let (center, scale) = this.fit(
                                        &graph,
                                        [
                                            f32::from(this.graph_bounds.size.width),
                                            f32::from(this.graph_bounds.size.height),
                                        ],
                                    );
                                    this.view.navigation.current.viewport.graph_center = center;
                                    this.view.navigation.current.viewport.graph_scale = scale;
                                    this.graph_changed(cx);
                                }
                            })),
                    )
                    .child(
                        Button::new("center-graph")
                            .xsmall()
                            .ghost()
                            .label("Center selection").icon(IconName::Focus)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.center_graph(cx);
                                this.graph_changed(cx);
                            })),
                    )
                    .child(
                        Button::new("zoom-out")
                            .xsmall()
                            .ghost()
                            .icon(IconName::ZoomOut)
                            .accessibility_label("Zoom out")
                            .tooltip(format!("Zoom out ({COMMAND_KEY}-)"))
                            .disabled(scale <= 0.15)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.view.navigation.current.viewport.graph_scale =
                                    (this.view.navigation.current.viewport.graph_scale / 1.2)
                                        .max(0.15);
                                this.graph_changed(cx);
                            })),
                    )
                    .content(div().font_family(cx.theme().mono_font_family.clone()).child(format!("{:.0}%", scale * 100.)))
                    .child(Button::new("zoom-in").xsmall().ghost().icon(IconName::ZoomIn)
                        .accessibility_label("Zoom in").tooltip(format!("Zoom in ({COMMAND_KEY}+)")).disabled(scale >= 3.).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.view.navigation.current.viewport.graph_scale =
                                (this.view.navigation.current.viewport.graph_scale * 1.2).min(3.);
                            this.graph_changed(cx);
                        }),
                    ))
                    .child(Button::new("graph-overview-toggle").xsmall().ghost().icon(IconName::Map)
                        .tooltip("Show or hide the overview. Drag its header to move it")
                        .accessibility_label("Toggle graph overview")
                        .on_click(cx.listener(|this, _, _, cx| { this.graph_overview.visible = !this.graph_overview.visible; cx.notify(); })))
                    .child(Button::new("graph-help").xsmall().ghost().icon(IconName::Info)
                        .accessibility_label("Graph navigation help")
                        .tooltip(format!("Scroll or middle-drag to pan, {COMMAND_KEY}scroll to zoom. T and F mark taken and fall-through edges")))),
            )
            .child(div().flex_1().min_h_0().child(surface))
            .into_any_element()
    }
}

//
// MARK: Painting
//
/// Paints the routes of `edges` and their arrowheads.
///
/// - Axis-aligned segments are painted as quads. Tessellating every route as a path each
///   frame costs far more on a large function zoomed out.
/// - Arrowheads are batched into one path per color and width.
/// - `style` returns the opaque color and width of an edge.
/// - `place` maps a layout point into the window.
fn paint_edges(
    graph: &Graph,
    edges: &[usize],
    style: &dyn Fn(&kirin_app::program_view::graph::Edge) -> (Hsla, f32),
    place: impl Fn([f32; 2]) -> Point<Pixels>,
    arrow: f32,
    device: f32,
    window: &mut Window,
) {
    // Snap to whole device pixels so a one-pixel line stays one pixel wide.
    let snap = |v: Pixels| px((f32::from(v) * device).round() / device);
    let mut heads: Vec<(Hsla, f32, PathBuilder)> = Vec::new();

    for edge in edges.iter().map(|index| &graph.edges[*index]) {
        let (color, width) = style(edge);
        let half = px(width / 2.);
        let points: Vec<_> = edge.points.iter().map(|p| place(*p)).collect();

        for pair in points.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let rect = if (a.x - b.x).abs() < px(0.01) {
                let x = snap(a.x - half);
                Bounds::from_corners(
                    point(x, snap(a.y.min(b.y) - half)),
                    point(x + px(width), snap(a.y.max(b.y) + half)),
                )
            } else if (a.y - b.y).abs() < px(0.01) {
                let y = snap(a.y - half);
                Bounds::from_corners(
                    point(snap(a.x.min(b.x) - half), y),
                    point(snap(a.x.max(b.x) + half), y + px(width)),
                )
            } else {
                // Only the stacked fallback draws slanted lines.
                let mut path = PathBuilder::stroke(px(width));
                path.move_to(a);
                path.line_to(b);

                if let Ok(path) = path.build() {
                    window.paint_path(path, color);
                }
                continue;
            };
            window.paint_quad(fill(rect, color));
        }
        if let Some(&tip) = points.last() {
            let index = heads
                .iter()
                .position(|(c, w, _)| *c == color && *w == width)
                .unwrap_or_else(|| {
                    heads.push((color, width, PathBuilder::stroke(px(width))));
                    heads.len() - 1
                });
            let path = &mut heads[index].2;
            path.move_to(tip + point(px(-arrow), px(-arrow * 1.6)));
            path.line_to(tip);
            path.line_to(tip + point(px(arrow), px(-arrow * 1.6)));
        }
    }
    for (color, _, path) in heads {
        if let Ok(path) = path.build() {
            window.paint_path(path, color);
        }
    }
}

/// Shape painted for a block drawn without text, relative to the surface.
enum Mark {
    /// Filled rectangle with the corner rounding of blocks.
    Fill(Bounds<Pixels>, Hsla),

    /// Filled rectangle with square ends, used as a rule.
    Line(Bounds<Pixels>, Hsla),

    /// Outline of a block.
    Border(Bounds<Pixels>, Hsla),
}

/// Colors of the bars that stand for text below `DETAIL_SCALE`.
struct Palette {
    text: Hsla,
    address: Hsla,
    selected_address: Hsla,
    label: Hsla,
    comment: Hsla,

    /// Colors indexed by `Kind as usize`.
    kinds: [Option<Hsla>; KINDS.len()],
}
const KINDS: [kirin_app::program_view::assembly::Kind; 9] = {
    use kirin_app::program_view::assembly::Kind::*;
    [
        Mnemonic,
        Register,
        Number,
        String,
        Symbol,
        Punctuation,
        Keyword,
        Comment,
        Address,
    ]
};

/// Returns the words of a line as column ranges, with the token kind each word starts in.
///
/// A word is a run of non-whitespace characters. Columns count characters, not bytes.
fn words(
    line: &kirin_app::program_view::assembly::Line,
) -> impl Iterator<
    Item = (
        std::ops::Range<usize>,
        Option<kirin_app::program_view::assembly::Kind>,
    ),
> + '_ {
    let mut tokens = line.tokens.iter().peekable();
    let mut characters = line.text.char_indices().enumerate().peekable();
    std::iter::from_fn(move || {
        while characters
            .next_if(|(_, (_, c))| c.is_whitespace())
            .is_some()
        {}
        let (start, (byte, _)) = characters.next()?;
        let mut end = start + 1;

        while characters
            .next_if(|(_, (_, c))| !c.is_whitespace())
            .is_some()
        {
            end += 1;
        }
        while tokens.next_if(|(range, _)| range.end <= byte).is_some() {}
        let kind = tokens
            .peek()
            .filter(|(range, _)| range.start <= byte)
            .map(|(_, kind)| *kind);
        Some((start..end, kind))
    })
}

/// Rounds a logical coordinate to whole device pixels, with halves toward zero.
///
/// This matches how GPUI snaps explicit lengths.
fn snap_to_device(value: f32, device: f32) -> f32 {
    ((value * device).abs() - 0.5).ceil().copysign(value) / device
}

/// Places a block row at `(top, height)` relative to the top edge of the block.
fn at<E: Styled>(element: E, (top, height): (f32, f32)) -> E {
    element
        .absolute()
        .left_0()
        .right_0()
        .top(px(top))
        .h(px(height))
}

#[cfg(test)]
mod tests {
    #[core::prelude::v1::test]
    fn layout_keys_distinguish_snapshots_with_the_same_revision() {
        use super::{Arc, GraphKey};
        let first = Arc::new(kirin_core::program::sample());
        let second = Arc::new(first.as_ref().clone());
        assert_eq!(first.revision, second.revision);
        let key = GraphKey::new(0x1000, &first, None);
        assert!(key == GraphKey::new(0x1000, &first.clone(), None));
        assert!(key != GraphKey::new(0x1000, &second, None));
        assert!(key != GraphKey::new(0x1040, &first, None));
        let anchor = key.program.clone();
        drop(first);
        assert!(anchor.upgrade().is_none());
        assert!(anchor.ptr_eq(&key.program));
    }

    #[core::prelude::v1::test]
    fn words_carry_the_kind_of_token_they_start_in() {
        use kirin_app::program_view::assembly::{Kind, Line};
        let line = Line {
            text: "mov  eax, [rbx+0x8]  ; é note".into(),
            tokens: vec![
                (0..3, Kind::Mnemonic),
                (5..8, Kind::Register),
                (10..11, Kind::Punctuation),
                (21..34, Kind::Comment),
            ],
        };
        let words: Vec<_> = super::words(&line).collect();
        assert_eq!(
            words,
            [
                (0..3, Some(Kind::Mnemonic)),
                (5..9, Some(Kind::Register)),
                (10..19, Some(Kind::Punctuation)),
                (21..22, Some(Kind::Comment)),
                // Columns count characters, not bytes.
                (23..24, Some(Kind::Comment)),
                (25..29, Some(Kind::Comment)),
            ]
        );
        let blank = Line {
            text: "   ".into(),
            tokens: vec![],
        };
        assert_eq!(super::words(&blank).count(), 0);
    }

    #[core::prelude::v1::test]
    fn snapped_rows_tile_their_block() {
        for device in [1., 1.25, 1.5, 2.] {
            for scale in [0.15, 0.37, 0.8, 1., 1.33, 2.71, 3.] {
                let top = super::snap_to_device(103.37, device);
                let mut edge = top;

                for row in 1..=40 {
                    let next = super::snap_to_device(103.37 + 24. * row as f32 * scale, device);
                    assert!(next >= edge);

                    // Whole device pixels, so GPUI keeps them as they are.
                    let pixels = (next - edge) * device;
                    assert!((pixels - pixels.round()).abs() < 1e-2, "{scale} @ {device}");
                    edge = next;
                }
                let bottom = super::snap_to_device(103.37 + 24. * 40. * scale, device);
                assert!((edge - bottom).abs() < 1e-3, "rows end at the block's edge");
            }
        }
    }
}
