//! Customizes dock panel chrome and preserves live panels during layout resets.
use gpui_kit::{
    component::{
        ActiveTheme, IconName, Sizable,
        button::{Button, ButtonVariants},
        dock::*,
    },
    prelude::FluentBuilder,
    *,
};
use std::{cell::RefCell, collections::HashMap, rc::Rc, sync::Arc};

/// A panel's drag and the panel, for its preview.
type TitleDrag = (DragPanel, Arc<dyn BasePanelView>);

thread_local! {
    /// A panel drag its title starts, handed from the tab bar to the title
    /// it renders: a detached window's only panel, whose header otherwise
    /// moves the window.
    static TITLE_DRAG: RefCell<HashMap<EntityId, TitleDrag>> = RefCell::default();
}

/// Shared title typography for standalone headers, dock tabs, and drag previews.
pub fn panel_title(
    name: impl Into<SharedString>,
    detail: impl Into<SharedString>,
    cx: &App,
) -> Div {
    let detail = detail.into();
    div()
        .flex()
        .items_center()
        .min_w_0()
        .text_xs()
        .font_family(cx.theme().font_family.clone())
        .font_weight(FontWeight::MEDIUM)
        // With a detail ("Decompiler: name"), the detail gives way first.
        .child(
            div()
                .min_w_0()
                .truncate()
                .when(!detail.is_empty(), |name| name.flex_shrink_0())
                .child(name.into()),
        )
        .when(!detail.is_empty(), |title| {
            title.child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::NORMAL)
                    .text_color(cx.theme().muted_foreground)
                    .child(detail),
            )
        })
}

/// The widest a tab's title gets; longer names are cut at the end.
const TAB_TITLE_MAX: f32 = 220.;

/// A tab's title, with the tab's close button after it, as in VS Code: the
/// active tab always shows it, others on hover. Unsaved changes show a dot
/// in its place, which turns into the close button on hover. A middle click
/// anywhere on the tab closes it, and `tooltip`, when given, explains it.
pub fn tab_title(
    panel: EntityId,
    title: impl IntoElement,
    tooltip: Option<SharedString>,
    modified: bool,
    cx: &App,
) -> Stateful<Div> {
    let (active, closable) = super::tabs::tab_state(panel, cx);
    // The panel's handle, which drags it rather than moving a detached
    // window: the whole tab, or a lone panel's title text (its header,
    // which the title would fill, moves the window).
    let alone = super::tabs::alone(panel, cx);
    let hover: SharedString = format!("tab-{}", panel.as_u64()).into();
    let slot = closable || modified;
    // Reaches into the tab's padding (12px across, the rest of its height),
    // so a middle click or hover anywhere on the tab counts. The close slot
    // sits nearer the end, as the kit's own close button did.
    div()
        .id(("tab-title", panel))
        .group(hover.clone())
        .flex()
        .items_center()
        .gap_1()
        .min_w_0()
        .mx(px(-12.))
        .pl(px(12.))
        .pr(px(if slot { 6. } else { 12. }))
        .my(px(-8.))
        .py(px(8.))
        .child(
            // The text alone, as a single panel's title fills its header.
            div()
                .id(("tab-title-text", panel))
                .flex()
                .items_center()
                .min_w_0()
                .max_w(px(TAB_TITLE_MAX))
                .child(title)
                .when(alone, |text| {
                    text.on_mouse_down(MouseButton::Left, |event, _, _| {
                        super::detached::handle_pressed(event)
                    })
                })
                .when_some(
                    TITLE_DRAG.with_borrow_mut(|drags| drags.remove(&panel)),
                    |title, (drag, preview)| {
                        title.on_drag(drag, move |drag, offset, _, cx| {
                            cx.stop_propagation();
                            drag.set_drag_offset(offset);
                            drag.set_preview_size(size(px(240.), px(30.)));
                            cx.new(|_| PanelPreview(preview.clone()))
                        })
                    },
                ),
        )
        .when(slot, |tab| {
            tab.child(close_slot(panel, hover, active, closable, modified, cx))
        })
        .on_mouse_up(MouseButton::Middle, move |_, window, cx| {
            cx.stop_propagation();
            super::tabs::close(PanelId::from(panel), window, cx);
        })
        .when(!alone, |tab| {
            tab.on_mouse_down(MouseButton::Left, |event, _, _| {
                super::detached::handle_pressed(event)
            })
        })
        .when_some(tooltip, |title, tooltip| {
            title.tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(tooltip.clone()).build(window, cx)
            })
        })
}

/// The close button's place: the button, an unsaved dot, or both in turn.
fn close_slot(
    panel: EntityId,
    hover: SharedString,
    active: bool,
    closable: bool,
    modified: bool,
    cx: &App,
) -> Div {
    use gpui_kit::component::{
        IconName, Sizable,
        button::{Button, ButtonCustomVariant, ButtonVariants},
    };
    // Shown at rest only on an active tab without unsaved changes, where
    // no dot takes its place.
    let at_rest = active && !modified;
    div()
        .relative()
        .flex_shrink_0()
        .size(px(20.))
        .when(modified, |slot| {
            slot.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    // A closable tab's dot gives way to its button on hover.
                    .when(closable, |dot| {
                        dot.group_hover(hover.clone(), |dot| dot.invisible())
                    })
                    .child(
                        div()
                            .size(px(8.))
                            .rounded_full()
                            .bg(cx.theme().foreground.opacity(0.7)),
                    ),
            )
        })
        .when(closable, |slot| {
            slot.child(
                div()
                    .absolute()
                    .inset_0()
                    .when(!at_rest, |button| {
                        button
                            .invisible()
                            .group_hover(hover, |button| button.visible())
                    })
                    .child(
                        Button::new(("close-tab", panel.as_u64()))
                            .icon(IconName::Close)
                            .xsmall()
                            // As the kit's close button: a stronger hover than
                            // ghost, which matches the inactive tab bar.
                            .custom(
                                ButtonCustomVariant::new(cx)
                                    .foreground(cx.theme().secondary_foreground)
                                    .hover(*cx.theme().tokens.secondary_hover)
                                    .active(*cx.theme().tokens.secondary_active),
                            )
                            .tab_stop(false)
                            .tooltip("Close")
                            .on_click(move |_, window, cx| {
                                cx.stop_propagation();
                                super::tabs::close(PanelId::from(panel), window, cx);
                            }),
                    ),
            )
        })
}

/// Closes a panel that its group will not, being the last of its dock
/// region: the region goes (the center becomes empty tabs). True when the
/// panel was closed, or may not be; false when its group should close it.
pub fn close_sole_panel(
    area: &mut DockArea,
    id: PanelId,
    window: &mut Window,
    cx: &mut Context<DockArea>,
) -> bool {
    if area.is_locked() || area.panel(id).is_none_or(|panel| !panel.closable(cx)) {
        return true;
    }
    if area.is_zoomed() {
        area.set_zoomed_out(window, cx);
    }
    // Only replace a region when this is still its sole panel.
    let placement = [
        DockPlacement::Center,
        DockPlacement::Left,
        DockPlacement::Right,
        DockPlacement::Bottom,
    ]
    .into_iter()
    .find(|&p| area.layout(p).is_some_and(|tree| tree.panels().eq([id])));
    let Some(placement) = placement else {
        return false;
    };
    if placement == DockPlacement::Center {
        area.set_dock(placement, DockLayout::tabs(), window, cx);
    } else {
        area.remove_dock(placement, window, cx);
    }
    true
}

pub fn dock_area(window: &mut Window, cx: &mut App) -> (Entity<DockArea>, Rc<DockSkin>) {
    let mut skin = None;
    let area = cx.new(|cx| {
        let stock = DockSkin::new(cx);
        skin = Some(stock.clone());
        DockArea::new("kirin-workspace", Some(1), window, cx)
            .with_renderer(Rc::new(RecoverySkin(stock, cx.weak_entity())))
    });
    let skin = skin.expect("skin constructed with dock");
    // Tabs draw their own close button (`tab_title`).
    skin.set_close_button_visible(false, cx);
    (area, skin)
}

struct RecoverySkin(Rc<DockSkin>, WeakEntity<DockArea>);
impl DockAreaRenderer for RecoverySkin {
    fn frame(&self, window: &mut Window, cx: &mut App) -> Stateful<Div> {
        self.0.frame(window, cx)
    }
    fn center_frame(&self, window: &mut Window, cx: &mut App) -> Stateful<Div> {
        self.0.center_frame(window, cx)
    }
    fn split_frame(
        &self,
        node: NodeId,
        axis: Axis,
        window: &mut Window,
        cx: &mut App,
    ) -> Stateful<Div> {
        self.0.split_frame(node, axis, window, cx)
    }
    fn render_split_handle(
        &self,
        handle: &gpui_kit::base::ResizeHandleContext,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        self.0.render_split_handle(handle, window, cx)
    }
    fn closed_dock_extent(&self, placement: DockPlacement) -> Pixels {
        self.0.closed_dock_extent(placement)
    }
    fn render_dock(
        &self,
        dock: &DockContext,
        content: AnyElement,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        self.0.render_dock(dock, content, window, cx)
    }
    fn build_placeholder(
        &self,
        state: &PanelState,
        _: &mut Window,
        cx: &mut App,
    ) -> Option<Arc<dyn BasePanelView>> {
        super::layout::reuse_panel(state, cx).or_else(|| {
            Some(panel_handle(cx.new(|cx| {
                crate::panels::placeholder::UnavailablePanel::new(state.clone(), cx)
            })))
        })
    }
    fn tab_group_renderer(&self) -> Rc<dyn TabGroupRenderer> {
        Rc::new(PanelHeaders {
            stock: self.0.tab_group_renderer(),
            area: self.1.clone(),
        })
    }
}

// Keep stock docking chrome and drop targets, adding affordances to single-panel headers.
struct PanelHeaders {
    stock: Rc<dyn TabGroupRenderer>,
    area: WeakEntity<DockArea>,
}
impl TabGroupRenderer for PanelHeaders {
    fn frame(&self, group: &TabGroupContext, window: &mut Window, cx: &mut App) -> Stateful<Div> {
        // Where a tab dragged from another window lands.
        self.stock
            .frame(group, window, cx)
            .child(super::detached::record_group(group.node(), window))
    }
    fn content_frame(
        &self,
        group: &TabGroupContext,
        window: &mut Window,
        cx: &mut App,
    ) -> Stateful<Div> {
        self.stock.content_frame(group, window, cx)
    }
    fn render_tab_bar(
        &self,
        group: &TabGroupContext,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        // A detached window has no title bar: its tab bars move it, and
        // the top corners' hold its window buttons.
        let detached = super::detached::host(super::workspaces::own_id(window), cx).is_some();
        let bar = self.tab_bar(group, detached, window, cx);
        if !detached {
            return bar;
        }
        let (right, left) = self
            .area
            .upgrade()
            .map(|area| super::detached::corner_groups(area.read(cx)))
            .unwrap_or_default();
        let node = Some(group.node());
        let tabs = group.panels().iter().filter(|p| p.visible(cx)).count() > 1;
        div()
            .flex()
            .w_full()
            .when(left == node, |row| {
                row.children(super::detached::window_buttons(true, tabs, window, cx))
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(super::detached::title_area(bar)),
            )
            .when(right == node, |row| {
                row.children(super::detached::window_buttons(false, tabs, window, cx))
            })
            .into_any_element()
    }
    fn render_active_panel(
        &self,
        panel: AnyView,
        group: &TabGroupContext,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        self.stock.render_active_panel(panel, group, window, cx)
    }
    fn render_drop_indicator(
        &self,
        indicator: DropIndicator,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        self.stock.render_drop_indicator(indicator, window, cx)
    }
    fn render_empty(
        &self,
        group: &TabGroupContext,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        self.stock.render_empty(group, window, cx)
    }
}
impl PanelHeaders {
    /// Whether this dock holds one panel.
    fn sole(&self, cx: &App) -> bool {
        self.area
            .upgrade()
            .is_some_and(|area| super::detached::panels(area.read(cx)).len() == 1)
    }

    fn tab_bar(
        &self,
        group: &TabGroupContext,
        detached: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        super::tabs::record(group, cx);
        super::tabs::stash_search(group, window, cx);
        // A detached window's only panel: its title drags the panel, so it
        // can dock elsewhere; the rest of the header moves the window.
        let sole = (detached && self.sole(cx) && !group.is_locked())
            .then(|| {
                let (index, panel) = group
                    .panels()
                    .iter()
                    .enumerate()
                    .find(|(_, panel)| panel.visible(cx))?;
                let drag = group.drag_panel(index, cx)?;
                let id = EntityId::from(panel.panel_id(cx).as_u64());
                TITLE_DRAG.with_borrow_mut(|drags| drags.insert(id, (drag, (*panel).clone())));
                Some(id)
            })
            .flatten();
        let bar = self.stock.render_tab_bar(group, window, cx);
        // One its title did not take is not left for a later frame.
        if let Some(id) = sole {
            TITLE_DRAG.with_borrow_mut(|drags| drags.remove(&id));
        }
        let visible: Vec<_> = group
            .panels()
            .iter()
            .enumerate()
            .filter(|(_, p)| p.visible(cx))
            .collect();
        let [(index, panel)] = visible.as_slice() else {
            return bar;
        };
        if self
            .area
            .upgrade()
            .is_none_or(|area| area.read(cx).is_locked())
        {
            return bar;
        }
        let movable = !group.is_locked();
        let id = panel.panel_id(cx);
        // In a detached window the header's empty space moves the window
        // instead; the tab itself still drags the panel.
        let drag = (movable && !group.is_draggable() && !detached)
            .then(|| group.drag_panel(*index, cx))
            .flatten();
        let area = self.area.clone();
        let group = group.clone();
        let drop_group = group.clone();
        let preview_panel = (*panel).clone();
        div()
            .flex()
            .items_center()
            .w_full()
            .child(
                div()
                    .id("standalone-panel-header")
                    .flex_1()
                    .min_w_0()
                    .child(bar)
                    .when(movable, |header| {
                        header
                            .drag_over::<DragPanel>(|header, _, _, cx| {
                                header.bg(cx.theme().selection)
                            })
                            .on_drop(move |drag: &DragPanel, window, cx| {
                                drop_group.drop_panel(drag.clone(), None, true, window, cx);
                            })
                    })
                    .when_some(drag, |header, drag| {
                        header
                            .cursor_grab()
                            .on_drag(drag, move |drag, offset, _, cx| {
                                cx.stop_propagation();
                                drag.set_drag_offset(offset);
                                drag.set_preview_size(size(px(240.), px(30.)));
                                cx.new(|_| PanelPreview(preview_panel.clone()))
                            })
                    }),
            )
            // A detached window's only panel closes with its window, whose
            // close button returns it; one beside it would close the panel.
            .when(
                panel.closable(cx) && !(detached && self.sole(cx)),
                |header| {
                    header.child(
                        Button::new("close-standalone-panel")
                            .xsmall()
                            .ghost()
                            .icon(IconName::Close)
                            .accessibility_label("Close panel")
                            .tooltip("Close panel")
                            .mr_1()
                            .on_click(move |_, window, cx| {
                                let (area, group) = (area.clone(), group.clone());
                                let close = move |window: &mut Window, cx: &mut App| {
                                    let handled = area.update(cx, |area, cx| {
                                        close_sole_panel(area, id, window, cx)
                                    });
                                    if matches!(handled, Ok(false)) {
                                        group.close(id, window, cx);
                                    }
                                };
                                // A project's last view asks about its unsaved
                                // changes first.
                                match super::workspaces::by_id(super::workspaces::id(window), cx) {
                                    Some((_, workspace)) => workspace.update(cx, |this, cx| {
                                        this.close_view_asking(
                                            id,
                                            window,
                                            cx,
                                            move |_, window, cx| close(window, cx),
                                        )
                                    }),
                                    None => close(window, cx),
                                }
                            }),
                    )
                },
            )
            .into_any_element()
    }
}
struct PanelPreview(Arc<dyn BasePanelView>);
impl Render for PanelPreview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = PanelHandle::of(&self.0)
            .map(|panel| panel.title(window, cx))
            .unwrap_or_else(|| SharedString::from(self.0.panel_name(cx)).into_any_element());
        // Drag previews render outside the workspace's inherited text styles.
        div()
            .flex()
            .items_center()
            .w(px(240.))
            .h(px(30.))
            .px_2()
            .overflow_hidden()
            .whitespace_nowrap()
            .font_family(cx.theme().font_family.clone())
            .text_xs()
            .line_height(px(16.))
            .text_color(cx.theme().foreground)
            .bg(cx.theme().background)
            .border_1()
            .border_color(cx.theme().border)
            .rounded(cx.theme().radius)
            .shadow_sm()
            .child(div().flex_1().min_w_0().overflow_hidden().child(title))
    }
}
