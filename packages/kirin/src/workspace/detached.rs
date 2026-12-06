//! Detached windows: secondary windows that hold panels moved out of a main window.
//!
//! A panel gets here through Detach panel or by dragging its tab out of its window, like the
//! auxiliary editor windows of VS Code. Each detached window belongs to a single main window:
//!
//! - Its panels count as panels of the main window. `workspaces::id` returns the main window
//!   id, so a detached decompiler follows the program view in the main window.
//! - Its commands run through the workspace of the main window.
//! - Closing it closes its panels, and the session saves it with its main window.
//!
//! It has its own dock, so panels tab and split in it like in any other window.

use crate::{
    panels::companion::{Companion, CompanionPanel},
    workspace::{Workspace, workspaces},
};
use gpui_kit::{
    component::{
        ActiveTheme, Icon, IconName, Sizable, TitleBar,
        dock::{
            BasePanelView, DockArea, DockEvent, DockPlacement, DockSkin, DragPanel, InsertTarget,
            NodeId, PaneNode, PaneRef, PanelId,
        },
    },
    prelude::FluentBuilder,
    *,
};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
    sync::Arc,
    time::Duration,
};

type Panel = Arc<dyn BasePanelView>;

const PLACEMENTS: [DockPlacement; 4] = [
    DockPlacement::Center,
    DockPlacement::Left,
    DockPlacement::Right,
    DockPlacement::Bottom,
];

thread_local! {
    /// Position of a left press on a detached tab bar, until it moves the window or is released.
    static PRESS: Cell<Option<Point<Pixels>>> = const { Cell::new(None) };

    /// Position of the last press on a panel handle, read by the title area it bubbles to.
    ///
    /// A main window has no title area, so its handle presses are never consumed. The title
    /// area therefore compares positions instead of trusting a stale value.
    static ON_HANDLE: Cell<Option<Point<Pixels>>> = const { Cell::new(None) };

    /// If true, a panel is being moved between docks rather than closed.
    ///
    /// Panels check this on removal, because a closing program view would close its source.
    static MOVING: Cell<bool> = const { Cell::new(false) };

    /// Panel carried by the current tab drag and the last pointer position in its window.
    static DRAGGING: Cell<Option<(PanelId, Point<Pixels>)>> = const { Cell::new(None) };

    /// Last painted bounds of each tab group, keyed by own window id and node.
    ///
    /// A panel dropped from another window lands in the group under the pointer.
    static GROUPS: RefCell<HashMap<(u64, NodeId), Bounds<Pixels>>> = RefCell::default();
}

/// Width reserved for the macOS traffic lights at the top left of a window.
///
/// Matches the space the GPUI Kit `TitleBar` leaves: three 14 px buttons, 6 px apart,
/// starting at 9 px.
const TRAFFIC_LIGHTS: Pixels = px(72.);

/// Returns the window buttons for the left or right side (`left`) of the tab bars in a detached window.
///
/// The buttons follow the order and side that the desktop asks for, limited to those the
/// window manager supports. Returns `None` when the window manager draws its own
/// decorations or that side has no buttons. With `tabs`, the buttons continue the background
/// and bottom border of the tab strip.
pub fn window_buttons(left: bool, tabs: bool, window: &Window, cx: &App) -> Option<AnyElement> {
    // macOS draws the traffic lights itself over the top left corner. The left group only
    // leaves room for them, and fullscreen windows do not draw them.
    if cfg!(target_os = "macos") {
        if !left || window.is_fullscreen() {
            return None;
        }
        let theme = cx.theme();
        return Some(
            div()
                .flex_shrink_0()
                .w(TRAFFIC_LIGHTS)
                .when(tabs, |space| {
                    space
                        .bg(theme.tokens.tab_bar)
                        .border_b_1()
                        .border_color(theme.border)
                })
                .into_any_element(),
        );
    }
    if !matches!(window.window_decorations(), Decorations::Client { .. }) {
        return None;
    }
    #[cfg(target_os = "linux")]
    let layout = cx
        .button_layout()
        .unwrap_or_else(WindowButtonLayout::linux_default);
    #[cfg(not(target_os = "linux"))]
    let layout = WindowButtonLayout {
        left: [None; MAX_BUTTONS_PER_SIDE],
        right: [
            Some(WindowButton::Minimize),
            Some(WindowButton::Maximize),
            Some(WindowButton::Close),
        ],
    };
    let supported = window.window_controls();
    let buttons: Vec<WindowButton> = if left { layout.left } else { layout.right }
        .into_iter()
        .flatten()
        .filter(|button| match button {
            WindowButton::Minimize => supported.minimize,
            WindowButton::Maximize => supported.maximize,
            WindowButton::Close => true,
        })
        .collect();
    if buttons.is_empty() {
        return None;
    }
    let maximized = window.is_maximized();
    let theme = cx.theme();
    let row = div()
        .flex()
        .flex_shrink_0()
        .children(buttons.into_iter().map(|button| {
            let (id, icon, danger) = match button {
                WindowButton::Minimize => ("minimize", IconName::WindowMinimize, false),
                WindowButton::Maximize if maximized => ("restore", IconName::WindowRestore, false),
                WindowButton::Maximize => ("maximize", IconName::WindowMaximize, false),
                WindowButton::Close => ("close", IconName::WindowClose, true),
            };
            let (hover_bg, hover_fg, active_bg) = if danger {
                (theme.danger, theme.danger_foreground, theme.danger_active)
            } else {
                (
                    theme.secondary_hover,
                    theme.secondary_foreground,
                    theme.secondary_active,
                )
            };
            div()
                .id(id)
                .flex()
                .items_center()
                .justify_center()
                .w(px(36.))
                .text_color(theme.foreground)
                .hover(move |style| style.bg(hover_bg).text_color(hover_fg))
                .active(move |style| style.bg(active_bg).text_color(hover_fg))
                // Keeps the press from reaching the title area, which would move the window.
                .on_mouse_down(MouseButton::Left, |_, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                })
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();

                    match button {
                        WindowButton::Minimize => window.minimize_window(),
                        WindowButton::Maximize => window.zoom_window(),
                        WindowButton::Close => close(window, cx),
                    }
                })
                .child(Icon::new(icon).small())
        }));
    Some(
        div()
            .flex()
            .flex_shrink_0()
            .when(tabs, |buttons| {
                buttons
                    .bg(theme.tokens.tab_bar)
                    .border_b_1()
                    .border_color(theme.border)
            })
            .child(div().w(px(1.)).ml_1().bg(theme.border))
            .child(row)
            .when(left, |buttons| buttons.flex_row_reverse())
            .into_any_element(),
    )
}

/// Returns the tab groups of a detached `dock` that sit beside the window buttons.
///
/// The pair is `(top right, top left)`. A zoomed group fills the window, so it is both.
/// An open side dock holds the corner on its own side.
pub fn corner_groups(dock: &DockArea) -> (Option<NodeId>, Option<NodeId>) {
    if let Some(zoomed) = dock.zoomed_group() {
        return (Some(zoomed), Some(zoomed));
    }
    let side = |placement, right| {
        dock.is_dock_open(placement)
            .then(|| dock.layout(placement))
            .flatten()
            .and_then(|tree| corner(tree.root(), right))
    };
    let center = |right| {
        dock.layout(DockPlacement::Center)
            .and_then(|tree| corner(tree.root(), right))
    };
    (
        side(DockPlacement::Right, true).or_else(|| center(true)),
        side(DockPlacement::Left, false).or_else(|| center(false)),
    )
}

/// Returns the tab group at the top right (`right`) or top left of a layout.
fn corner(node: &PaneNode, right: bool) -> Option<NodeId> {
    match node.kind() {
        PaneRef::Tabs { panels, .. } => (!panels.is_empty()).then(|| node.id()),
        PaneRef::Split { axis, children, .. } => {
            let child = match axis {
                Axis::Horizontal if right => children.last(),
                _ => children.first(),
            };
            corner(child?, right)
        }
    }
}

/// Records a tab group's painted bounds, for a drop from another window.
pub fn record_group(node: NodeId, window: &Window) -> AnyElement {
    let own = workspaces::own_id(window);
    canvas(
        move |bounds, _, _| {
            GROUPS.with_borrow_mut(|groups| groups.insert((own, node), bounds));
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_full()
    .into_any_element()
}

/// Lets a tab dragged out of the window drawn by `root` be dropped outside it.
///
/// - Over another window of the same main window, the panel goes into the tab group under
///   the pointer, or otherwise where its kind opens.
/// - Anywhere else, it opens in a new detached window.
///
/// Wayland keeps the pointer events of a drag with the window where the drag began. The
/// release therefore arrives in this window even when it happens over a window above it,
/// and the window under the pointer learns that it has the pointer only afterwards.
pub fn drag_out(root: Div) -> Div {
    root.on_drag_move::<DragPanel>(|event, _, cx| {
        DRAGGING.set(Some((event.drag(cx).panel(), event.event.position)));
    })
    .capture_any_mouse_up(|event, window, cx| released(event, false, window, cx))
    .on_mouse_up_out(MouseButton::Left, |event, window, cx| {
        released(event, true, window, cx)
    })
}

//
// MARK: Dragging out
//
/// Handles a left release in a window, inside or `outside` its bounds, that may end a tab drag.
fn released(event: &MouseUpEvent, outside: bool, window: &mut Window, cx: &mut App) {
    if event.button != MouseButton::Left {
        return;
    }
    let Some((panel, last)) = DRAGGING.take() else {
        return;
    };

    // A stale record belongs to an earlier drag that was dropped elsewhere.
    if !cx.has_active_drag() || last != event.position {
        return;
    }
    let source = window.window_handle();
    let Some((_, workspace)) = workspaces::by_id(workspaces::id(window), cx) else {
        return;
    };
    let workspace = workspace.downgrade();
    cx.spawn(async move |cx| {
        // The window under the pointer learns that it has the pointer only after the release.
        // Most compositors report it at once, but Smithay-based ones wait for the next motion.
        // Wait until another window has the pointer or this one lost it, for at most 500 ms.
        for _ in 0..10 {
            cx.background_executor()
                .timer(Duration::from_millis(50))
                .await;
            let settled = cx.update(|cx| {
                let Some(workspace) = workspace.upgrade() else {
                    return true;
                };
                family(&workspace, cx).iter().any(|(handle, _)| {
                    handle
                        .update(cx, |_, window, _| {
                            window.is_window_hovered() != (*handle == source)
                        })
                        .unwrap_or(false)
                })
            });

            if settled {
                break;
            }
        }
        cx.update(|cx| dropped(workspace, source, panel, outside, cx));
    })
    .detach();
}

/// Finishes a tab drag released in the window `source`, inside or `outside` its bounds.
///
/// - If the pointer is over another window of the same main window, the panel moves there.
/// - Otherwise, a release outside `source` moves the panel into a new detached window.
/// - A release inside `source` over no other window was already handled by the dock.
fn dropped(
    workspace: WeakEntity<Workspace>,
    source: AnyWindowHandle,
    panel: PanelId,
    outside: bool,
    cx: &mut App,
) {
    let Some(workspace) = workspace.upgrade() else {
        return;
    };
    let main = workspace.read(cx).handle;
    let Some((holder, source_dock)) = workspace.read(cx).dock_holding(panel, cx) else {
        return;
    };

    if holder != source || !detachable(&source_dock, panel, cx) {
        return;
    }
    let family = family(&workspace, cx);
    let target = family
        .into_iter()
        .filter(|(handle, _)| *handle != source)
        .find_map(|(handle, dock)| {
            handle
                .update(cx, |_, window, cx| {
                    window.is_window_hovered().then(|| {
                        let node = group_at(&dock, window.mouse_position(), window, cx);
                        (handle, dock, node)
                    })
                })
                .ok()
                .flatten()
        });
    // The only panel of a detached window stays when dropped outside the family, because
    // dragging that window by its tab bar is a window move.
    if target.is_none() && (!outside || source != main && panels(source_dock.read(cx)).len() == 1) {
        return;
    }
    let Ok(Some(taken)) = source.update(cx, |_, window, cx| take(&source_dock, panel, window, cx))
    else {
        return;
    };
    let weak = workspace.downgrade();

    match target {
        None => {
            open(main, weak, None, vec![taken], cx);
            workspace.update(cx, |workspace, cx| workspace.save(cx));
        }
        Some((handle, dock, node)) => {
            let _ = handle.update(cx, |_, window, cx| {
                match node {
                    Some(node) => dock.update(cx, |dock, cx| {
                        dock.add_panel_view(taken, DockPlacement::Center, None, window, cx);
                        let target = InsertTarget::Tabs {
                            node,
                            ix: None,
                            activate: true,
                        };
                        dock.move_panel(panel, target, window, cx);
                    }),
                    None if handle == main => {
                        workspace.update(cx, |workspace, cx| workspace.receive(taken, window, cx))
                    }
                    None => dock.update(cx, |dock, cx| {
                        dock.add_panel_view(taken, DockPlacement::Center, None, window, cx);
                        dock.select_panel(panel, window, cx);
                    }),
                }
                if let Some(view) = dock.read(cx).panel(panel).cloned() {
                    window.focus(&view.focus_handle(cx), cx);
                }
                window.activate_window();
            });
            workspace.update(cx, |workspace, cx| workspace.save(cx));
        }
    }
}

/// Returns a main window and its detached windows, each with its dock.
fn family(workspace: &Entity<Workspace>, cx: &App) -> Vec<(AnyWindowHandle, Entity<DockArea>)> {
    let workspace = workspace.read(cx);
    let mut family = vec![(workspace.handle, workspace.dock.clone())];
    family.extend(
        of(workspace.window_id, cx)
            .into_iter()
            .map(|(handle, host)| (handle, host.read(cx).dock.clone())),
    );
    family
}

/// Returns `true` if `panel` may leave its window.
///
/// These are the panel kinds whose menu offers Detach panel.
fn detachable(dock: &Entity<DockArea>, panel: PanelId, cx: &App) -> bool {
    dock.read(cx).panel(panel).is_some_and(|view| {
        let view = view.view();
        view.clone()
            .downcast::<crate::panels::program::ProgramPanel>()
            .is_ok()
            || view
                .clone()
                .downcast::<crate::panels::decompiler::DecompilerPanel>()
                .is_ok()
            || view.downcast::<CompanionPanel>().is_ok()
    })
}

/// Returns the tab group of `dock` under `position` in its window.
fn group_at(
    dock: &Entity<DockArea>,
    position: Point<Pixels>,
    window: &Window,
    cx: &App,
) -> Option<NodeId> {
    let own = workspaces::own_id(window);
    let dock = dock.read(cx);

    // Groups in a closed side dock are not on screen.
    let live = |node: NodeId| {
        PLACEMENTS
            .iter()
            .filter(|&&placement| {
                placement == DockPlacement::Center || dock.is_dock_open(placement)
            })
            .filter_map(|&placement| dock.layout(placement))
            .any(|tree| tree.find_node(node).is_some())
    };
    GROUPS.with_borrow_mut(|groups| {
        // Drops groups that were removed or merged since they were painted.
        groups.retain(|(window, node), _| *window != own || live(*node));
        groups
            .iter()
            .find(|((window, _), bounds)| *window == own && bounds.contains(&position))
            .map(|((_, node), _)| *node)
    })
}

/// Wraps a detached tab bar so that it serves as the window title bar.
///
/// - Dragging it moves the window.
/// - Double-clicking it maximizes the window.
/// - Right-clicking it opens the window menu.
///
/// A press on a panel handle (a tab, or the header of a panel alone in its group) drags the
/// panel instead, see `handle_pressed`. Buttons opt out by preventing the default.
pub fn title_area(bar: AnyElement) -> AnyElement {
    div()
        .id("detached-title-area")
        .relative()
        .w_full()
        .child(bar)
        .child(
            canvas(
                |_, _, _| {},
                |_, _, window, _| {
                    window.on_mouse_event(|event: &MouseMoveEvent, phase, window, cx| {
                        if phase != DispatchPhase::Capture {
                            return;
                        }
                        let Some(start) = PRESS.get() else {
                            return;
                        };

                        if event.pressed_button != Some(MouseButton::Left) || cx.has_active_drag() {
                            PRESS.set(None);
                            return;
                        }

                        // This runs in the capture phase, ahead of the dock drag of a lone
                        // panel header, which spans the whole bar. GPUI starts its own drag
                        // past 2 px, after this handler.
                        if (event.position - start).magnitude() > 2. {
                            PRESS.set(None);
                            cx.stop_propagation();
                            window.start_window_move();
                        }
                    });
                },
            )
            .absolute()
            .size_full(),
        )
        .on_mouse_down(MouseButton::Left, |event, window, _| {
            let handle = ON_HANDLE.take() == Some(event.position);
            PRESS.set((!window.default_prevented() && !handle).then_some(event.position));
        })
        .on_mouse_up(MouseButton::Left, |_, _, _| PRESS.set(None))
        .on_mouse_down(MouseButton::Right, |event, window, _| {
            if !window.default_prevented() {
                window.show_window_menu(event.position);
            }
        })
        .on_click(|event, window, _| {
            if event.click_count() == 2 && !window.default_prevented() {
                window.zoom_window();
            }
        })
        .into_any_element()
}

/// Marks the left press being dispatched as a press on a panel handle.
///
/// Such a press drags the panel instead of moving a detached window. The handle calls this
/// before the press bubbles to the title area.
pub fn handle_pressed(event: &MouseDownEvent) {
    ON_HANDLE.set(Some(event.position));
}

/// Returns `true` if the panel being removed is moving to another dock rather than closing.
pub fn moving() -> bool {
    MOVING.get()
}

//
// MARK: Hosts
//
/// Global list of open detached windows.
#[derive(Default)]
struct Hosts(Vec<(AnyWindowHandle, WeakEntity<Host>)>);
impl Global for Hosts {}

/// Root view of a detached window.
pub struct Host {
    /// Window id of the owning main window.
    owner_id: u64,
    workspace: WeakEntity<Workspace>,
    handle: AnyWindowHandle,
    pub(crate) dock: Entity<DockArea>,
    _skin: Rc<DockSkin>,
    focus: FocusHandle,

    /// Window size in pixels as last rendered, saved with the session.
    size: (f32, f32),
    title: String,

    /// If true, the window has begun closing and must not start closing again.
    closing: bool,

    /// Observation of the command palette shown in this window, so it redraws on changes.
    palette: Option<(EntityId, Subscription)>,
}

/// Opens a detached window for `owner` that holds `panels` or restores a saved `state`.
///
/// The window opens from a task once the current update ends. A window cannot open while
/// another window updates, nor from effects flushed inside a platform callback, where the
/// Wayland state is borrowed.
pub fn open(
    owner: AnyWindowHandle,
    workspace: WeakEntity<Workspace>,
    state: Option<workspaces::DetachedState>,
    panels: Vec<Panel>,
    cx: &mut App,
) {
    cx.spawn(async move |cx| cx.update(|cx| open_now(owner, workspace, state, panels, cx)))
        .detach();
}

fn open_now(
    owner: AnyWindowHandle,
    workspace: WeakEntity<Workspace>,
    state: Option<workspaces::DetachedState>,
    panels: Vec<Panel>,
    cx: &mut App,
) {
    {
        let (width, height) = state
            .as_ref()
            .map_or((900., 640.), |state| (state.width, state.height));
        let owner_id = owner.window_id().as_u64();
        let returned = panels.clone();
        let result = gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(width.max(320.)), px(height.max(240.))),
                    cx,
                ))),
                window_min_size: Some(size(px(320.), px(240.))),
                window_decorations: Some(WindowDecorations::Client),
                window_background: WindowBackgroundAppearance::Transparent,
                ..TitleBar::window_options()
            },
            cx,
            move |window, cx| {
                cx.new(|cx| Host::new(owner_id, workspace.clone(), state, panels, window, cx))
            },
        );

        if let Err(error) = result {
            log::warn!(target: "kirin::ui", "Could not open a detached window: {error}");

            // Returns the panels to the main window so they do not vanish.
            if let Some(workspace) = workspace_of(owner, cx) {
                give(owner, workspace, returned, cx);
            }
        }
    }
}

fn workspace_of(owner: AnyWindowHandle, cx: &App) -> Option<WeakEntity<Workspace>> {
    workspaces::all(cx)
        .into_iter()
        .find(|(handle, _)| *handle == owner)
        .map(|(_, workspace)| workspace.downgrade())
}

/// Puts `panels` back in their main window, once the current update ends.
fn give(
    owner: AnyWindowHandle,
    workspace: WeakEntity<Workspace>,
    panels: Vec<Panel>,
    cx: &mut App,
) {
    if panels.is_empty() {
        return;
    }

    // Runs from a task for the same reason as `open`: this can follow a close callback.
    cx.spawn(async move |cx| {
        let _ = cx.update(|cx| {
            owner.update(cx, |_, window, cx| {
                let _ = workspace.update(cx, |workspace, cx| {
                    for panel in panels {
                        workspace.receive(panel, window, cx);
                    }
                });
                window.activate_window();
            })
        });
    })
    .detach();
}

/// Takes `panel` out of `dock` without closing it, so another dock can receive it.
pub fn take(
    dock: &Entity<DockArea>,
    panel: PanelId,
    window: &mut Window,
    cx: &mut App,
) -> Option<Panel> {
    let view = dock.read(cx).panel(panel)?.clone();
    MOVING.set(true);
    let removed = dock.update(cx, |dock, cx| remove(dock, view.view(), window, cx));
    MOVING.set(false);
    removed.then_some(view)
}

/// Removes a panel of any Kirin panel kind from `dock`.
///
/// `DockArea::remove_panel` is generic over the panel type, so each kind is tried in turn.
fn remove(
    dock: &mut DockArea,
    view: AnyView,
    window: &mut Window,
    cx: &mut Context<DockArea>,
) -> bool {
    fn by<P: gpui_kit::component::dock::Panel>(
        dock: &mut DockArea,
        view: &AnyView,
        window: &mut Window,
        cx: &mut Context<DockArea>,
    ) -> bool {
        match view.clone().downcast::<P>() {
            Ok(entity) => {
                dock.remove_panel(entity, window, cx);
                true
            }
            Err(_) => false,
        }
    }
    by::<crate::panels::program::ProgramPanel>(dock, &view, window, cx)
        || by::<crate::panels::decompiler::DecompilerPanel>(dock, &view, window, cx)
        || by::<CompanionPanel>(dock, &view, window, cx)
        || by::<crate::panels::welcome::WelcomePanel>(dock, &view, window, cx)
        || by::<crate::panels::placeholder::UnavailablePanel>(dock, &view, window, cx)
        || by::<crate::panels::placeholder::WorkingPanel>(dock, &view, window, cx)
}

/// Returns the panels in `dock`, ordered center, left, right, then bottom.
pub fn panels(dock: &DockArea) -> Vec<PanelId> {
    PLACEMENTS
        .iter()
        .filter_map(|&placement| dock.layout(placement))
        .flat_map(|tree| tree.panels().collect::<Vec<_>>())
        .collect()
}

/// Returns the detached window with id `window`, or `None` if it is not a detached window.
pub fn host(window: u64, cx: &App) -> Option<(AnyWindowHandle, Entity<Host>)> {
    hosts(cx)
        .into_iter()
        .find(|(handle, _)| handle.window_id().as_u64() == window)
}

fn hosts(cx: &App) -> Vec<(AnyWindowHandle, Entity<Host>)> {
    cx.try_global::<Hosts>()
        .map(|hosts| {
            hosts
                .0
                .iter()
                .filter_map(|(handle, host)| Some((*handle, host.upgrade()?)))
                .collect()
        })
        .unwrap_or_default()
}

/// Returns the detached windows of the main window with id `owner`.
pub fn of(owner: u64, cx: &App) -> Vec<(AnyWindowHandle, Entity<Host>)> {
    hosts(cx)
        .into_iter()
        .filter(|(_, host)| host.read(cx).owner_id == owner)
        .collect()
}

/// Returns the session state of the detached windows of `owner`.
pub fn snapshot(owner: u64, cx: &App) -> Vec<workspaces::DetachedState> {
    of(owner, cx)
        .into_iter()
        .map(|(_, host)| {
            let host = host.read(cx);
            workspaces::DetachedState {
                width: host.size.0,
                height: host.size.1,
                dock: host.dock.read(cx).dump(cx),
            }
        })
        .collect()
}

/// Closes the detached windows of `owner` with their panels when the main window closes.
pub fn close_all(owner: u64, cx: &mut App) {
    for (handle, host) in of(owner, cx) {
        host.update(cx, |host, _| host.closing = true);
        let _ = handle.update(cx, |_, window, _| window.remove_window());
    }
}

/// Closes the detached `window` by closing each of its panels as their tab close buttons do.
///
/// If the window holds the last view of a project, the user is asked about unsaved changes
/// first, and Cancel keeps the remaining panels open. The window closes once it is empty.
pub fn close(window: &mut Window, cx: &mut App) {
    let Some((_, host)) = host(workspaces::own_id(window), cx) else {
        return;
    };
    let (workspace, dock) = {
        let host = host.read(cx);
        (host.workspace.upgrade(), host.dock.clone())
    };
    let Some(workspace) = workspace else {
        window.remove_window();
        return;
    };
    let ids = panels(dock.read(cx));
    let program = ids.iter().any(|&id| {
        dock.read(cx).panel(id).is_some_and(|view| {
            view.view()
                .downcast::<crate::panels::program::ProgramPanel>()
                .is_ok()
        })
    });

    // Unsaved edits in program views are settled first, like closing their tab does.
    if program && !crate::panel_hub::allow_discarding_views(window, cx) {
        return;
    }
    workspace.update(cx, |workspace, cx| {
        workspace.close_detached(dock, ids, window, cx)
    });
}

/// Moves the panels of every detached window of `workspace` into its main window.
///
/// Closes the detached windows afterwards. Layout reset calls this first, because a reset
/// arranges all panels of the window.
pub fn gather(workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    for (handle, host) in of(workspace.window_id, cx) {
        let dock = host.update(cx, |host, _| {
            host.closing = true;
            host.dock.clone()
        });
        let taken = handle
            .update(cx, |_, window, cx| {
                let taken: Vec<Panel> = panels(dock.read(cx))
                    .into_iter()
                    .filter_map(|id| take(&dock, id, window, cx))
                    .collect();
                window.remove_window();
                taken
            })
            .unwrap_or_default();
        for panel in taken {
            workspace.receive(panel, window, cx);
        }
    }
}

//
// MARK: Host window
//
impl Host {
    fn new(
        owner_id: u64,
        workspace: WeakEntity<Workspace>,
        state: Option<workspaces::DetachedState>,
        panels: Vec<Panel>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // Set before adding panels, so they register under the main window as they arrive.
        let own = workspaces::own_id(window);
        workspaces::set_owner(own, Some(owner_id));
        crate::themes::apply(Some(window), cx);
        cx.observe_window_appearance(window, |_, window, cx| {
            crate::themes::apply(Some(window), cx);
            cx.notify();
        })
        .detach();

        // While active, the window publishes the menus of its main window to the macOS menubar.
        if super::menus::NATIVE {
            cx.observe_window_activation(window, |_, _, cx| cx.notify())
                .detach();
        }
        let (dock, skin) = super::dock_skin::dock_area(window, cx);

        if let Some(state) = state
            && let Err(error) = dock.update(cx, |dock, cx| dock.load(state.dock, window, cx))
        {
            log::warn!(target: "kirin::ui", "Could not restore a detached window: {error}");
        }
        let first = panels.first().map(|panel| panel.panel_id(cx));
        dock.update(cx, |dock, cx| {
            for panel in panels {
                dock.add_panel_view(panel, DockPlacement::Center, None, window, cx);
            }
            if let Some(first) = first {
                dock.select_panel(first, window, cx);
            }
        });

        if let Some(first) = first
            && let Some(panel) = dock.read(cx).panel(first).cloned()
        {
            window.focus(&panel.focus_handle(cx), cx);
        }
        cx.subscribe_in(
            &dock,
            window,
            |this, dock, event: &DockEvent, window, cx| {
                if !matches!(event, DockEvent::LayoutChanged) {
                    return;
                }
                dock.update(cx, |dock, cx| {
                    for placement in [
                        DockPlacement::Left,
                        DockPlacement::Right,
                        DockPlacement::Bottom,
                    ] {
                        if dock
                            .layout(placement)
                            .is_some_and(|tree| tree.panels().next().is_none())
                        {
                            dock.remove_dock(placement, window, cx);
                        }
                    }
                });

                // A window without panels has nothing to show.
                if self::panels(dock.read(cx)).is_empty() && !this.closing {
                    this.closing = true;
                    window.defer(cx, |window, _| window.remove_window());
                }
                workspaces::save_session(cx);
            },
        )
        .detach();

        // The command palette shown here belongs to the workspace of the main window.
        if let Some(workspace) = workspace.upgrade() {
            cx.observe(&workspace, |_, _, cx| cx.notify()).detach();
        }
        cx.observe(&crate::panel_hub::hub(cx), |_, _, cx| cx.notify())
            .detach();
        // A close request from the compositor behaves like the close button. It may ask about
        // unsaved changes, so the window closes itself once empty. It runs from a task,
        // because a prompt cannot open inside a platform callback.
        window.on_window_should_close(cx, move |window, cx| {
            let handle = window.window_handle();
            cx.spawn(async move |cx| {
                let _ = cx.update(|cx| handle.update(cx, |_, window, cx| close(window, cx)));
            })
            .detach();
            false
        });
        cx.on_release(move |this, cx| {
            workspaces::set_owner(this.handle.window_id().as_u64(), None);

            if cx.has_global::<Hosts>() {
                cx.global_mut::<Hosts>()
                    .0
                    .retain(|(handle, host)| *handle != this.handle && host.upgrade().is_some());
            }
            workspaces::save_session(cx);
        })
        .detach();
        let handle = window.window_handle();
        let entity = cx.entity().downgrade();
        cx.default_global::<Hosts>().0.push((handle, entity));
        let bounds = window.bounds().size;
        workspaces::save_session(cx);
        Self {
            owner_id,
            workspace,
            handle,
            dock,
            _skin: skin,
            focus: cx.focus_handle(),
            size: (f32::from(bounds.width), f32::from(bounds.height)),
            title: String::new(),
            closing: false,
            palette: None,
        }
    }

    /// Runs a command for this window through the workspace of its main window.
    fn run(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(workspace) = self.workspace.upgrade() {
            workspace.update(cx, |workspace, cx| {
                workspace.execute_command(id, window, cx)
            });
        }
    }

    /// Sets the window title from the most recently active project of the main window.
    fn update_title(&mut self, window: &mut Window, cx: &App) {
        let hub = crate::panel_hub::hub(cx).read(cx);
        let project = hub
            .sources
            .last_active
            .get(&self.owner_id)
            .and_then(|id| hub.contexts.get(id))
            .and_then(|context| {
                let project = hub.knowledge.get(&context.program.image)?;
                let mut title = project.title();

                if project.images.len() > 1 {
                    title = format!("{title} › {}", context.program.name);
                }
                if project.modified() {
                    title.push_str(" •");
                }
                Some(title)
            });
        let title = match project {
            Some(project) => format!("{project} — Kirin"),
            None => "Kirin".into(),
        };

        if title != self.title {
            window.set_window_title(&title);
            self.title = title;
        }
    }
}

impl Render for Host {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bounds = window.bounds().size;
        let size = (f32::from(bounds.width), f32::from(bounds.height));

        if size != self.size {
            self.size = size;
            workspaces::save_session(cx);
        }
        self.update_title(window, cx);
        let palette = self.workspace.upgrade().map(|workspace| {
            let shown = workspace.read(cx).palette_in(window);

            match shown {
                Some(state)
                    if self.palette.as_ref().map(|(id, _)| *id) != Some(state.entity_id()) =>
                {
                    let watch = cx.observe(&state, |_, _, cx| cx.notify());
                    self.palette = Some((state.entity_id(), watch));
                }
                None => self.palette = None,
                _ => {}
            }
            workspace.update(cx, |workspace, cx| workspace.render_palette(window, cx))
        });

        // Commands run in the workspace of the main window. That workspace decides which
        // commands can run, and its menus become the system menus while this window is active.
        let (listens, menus): (crate::command_actions::Listens, _) = match self.workspace.upgrade()
        {
            Some(workspace) => {
                let workspace = workspace.read(cx);
                let menus = super::menus::NATIVE.then(|| workspace.menus(cx));
                (Box::new(workspace.listens(cx)), menus)
            }
            None => (Box::new(|_| false), None),
        };

        if let Some(menus) = menus {
            let signature = super::menus::signature(&menus);
            super::menus::publish(&menus, &signature, window, cx);
        }
        let host = cx.entity().downgrade();
        let run: crate::command_actions::Run = Rc::new(move |id, window, cx| {
            let _ = host.update(cx, |this, cx| this.run(id, window, cx));
        });
        let radii = gpui_kit::component::window_corner_radii(window, cx);
        drag_out(div())
            .track_focus(&self.focus)
            .key_context("Workspace")
            .relative()
            .map(|root| crate::command_actions::listen(root, listens, run))
            .size_full()
            .flex()
            .flex_col()
            .bg(cx.theme().background)
            .rounded_tl(radii.top_left)
            .rounded_tr(radii.top_right)
            .rounded_bl(radii.bottom_left)
            .rounded_br(radii.bottom_right)
            .text_color(cx.theme().foreground)
            // There is no title bar. The tab bars move the window, see `title_area`.
            .child(div().flex_1().min_h_0().child(self.dock.clone()))
            .children(palette)
            .children(crate::widgets::form_popover::layer(window, cx))
    }
}

//
// MARK: Workspace integration
//
impl Workspace {
    /// Takes a panel back from a detached window into this main window.
    ///
    /// Program views and the welcome panel go to the center. Other panels go to the sidebar
    /// where their kind opens.
    pub(super) fn receive(&mut self, panel: Panel, window: &mut Window, cx: &mut Context<Self>) {
        let view = panel.view();
        let placement = if view
            .clone()
            .downcast::<crate::panels::program::ProgramPanel>()
            .is_ok()
            || view
                .clone()
                .downcast::<crate::panels::welcome::WelcomePanel>()
                .is_ok()
        {
            DockPlacement::Center
        } else if view
            .downcast::<CompanionPanel>()
            .is_ok_and(|companion| companion.read(cx).role() == Companion::Inventory)
        {
            DockPlacement::Left
        } else {
            DockPlacement::Right
        };

        if placement == DockPlacement::Center {
            let id = panel.panel_id(cx);
            self.dock.update(cx, |dock, cx| {
                dock.add_panel_view(panel.clone(), placement, None, window, cx);
                dock.select_panel(id, window, cx);
            });
            self.save(cx);
        } else {
            self.open_in_sidebar(panel.clone(), placement, window, cx);
        }
        window.focus(&panel.focus_handle(cx), cx);
    }

    /// Selects and focuses a program view in whichever window of this family holds it.
    ///
    /// `then` runs on the view first, for example to navigate.
    pub(super) fn show_view(
        &mut self,
        view: Entity<crate::panels::program::ProgramPanel>,
        then: impl FnOnce(
            &mut crate::panels::program::ProgramPanel,
            &mut Context<crate::panels::program::ProgramPanel>,
        ) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = PanelId::from(view.entity_id());

        match self.dock_holding(id, cx) {
            Some((handle, dock)) if handle != self.handle => cx.defer(move |cx| {
                let _ = handle.update(cx, |_, window, cx| {
                    view.update(cx, then);
                    dock.update(cx, |dock, cx| dock.select_panel(id, window, cx));
                    let focus = view.read(cx).focus.clone();
                    window.focus(&focus, cx);
                    window.activate_window();
                });
            }),
            _ => {
                view.update(cx, then);
                self.dock
                    .update(cx, |dock, cx| dock.select_panel(id, window, cx));
                let focus = view.read(cx).focus.clone();
                window.focus(&focus, cx);
            }
        }
    }

    /// Returns the dock that holds `panel` and its window.
    ///
    /// The dock is either the main dock or the dock of one of the detached windows.
    pub(super) fn dock_holding(
        &self,
        panel: PanelId,
        cx: &App,
    ) -> Option<(AnyWindowHandle, Entity<DockArea>)> {
        if self.dock.read(cx).panel(panel).is_some() {
            return Some((self.handle, self.dock.clone()));
        }
        of(self.window_id, cx)
            .into_iter()
            .find_map(|(handle, host)| {
                let dock = host.read(cx).dock.clone();
                dock.read(cx)
                    .panel(panel)
                    .is_some()
                    .then_some((handle, dock))
            })
    }

    /// Closes the panels `ids` of a detached `dock`, last first, like their tab close buttons.
    fn close_detached(
        &mut self,
        dock: Entity<DockArea>,
        mut ids: Vec<PanelId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(panel) = ids.pop() else {
            return;
        };
        self.close_view_asking(panel, window, cx, move |this, window, cx| {
            if let Some(view) = dock.read(cx).panel(panel).cloned() {
                dock.update(cx, |dock, cx| remove(dock, view.view(), window, cx));
            }
            this.close_detached(dock, ids, window, cx);
        });
    }

    /// Runs Detach panel on the focused panel of `window`.
    ///
    /// Moves the panel into a new detached window, or back to the main window when `window`
    /// is already detached.
    pub(super) fn detach_focused(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match super::tabs::command_panel(window, cx) {
            Some(panel) => self.detach_or_reattach(panel, window, cx),
            None => crate::widgets::alerts::toast(
                window,
                crate::widgets::alerts::Tone::Info,
                "Select a panel to detach first",
                cx,
            ),
        }
    }

    /// Moves `panel` from the dock of `window` to a new detached window.
    ///
    /// When `window` is itself detached, moves the panel back to the main window instead.
    pub(super) fn detach_or_reattach(
        &mut self,
        panel: PanelId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((handle, dock)) = self.dock_holding(panel, cx) else {
            return;
        };
        if handle != window.window_handle() {
            return;
        }
        let Some(panel) = take(&dock, panel, window, cx) else {
            return;
        };
        if handle == self.handle {
            open(self.handle, cx.entity().downgrade(), None, vec![panel], cx);
            self.save(cx);
        } else {
            give(self.handle, cx.entity().downgrade(), vec![panel], cx);
        }
    }
}

/// Adds Detach panel, or Reattach panel in a detached window, to the menu of panel `entity`.
pub fn menu_item(
    menu: gpui_kit::component::menu::PopupMenu,
    entity: EntityId,
    window: &Window,
) -> gpui_kit::component::menu::PopupMenu {
    let label = if workspaces::own_id(window) == workspaces::id(window) {
        "Detach panel"
    } else {
        "Reattach panel"
    };
    menu.item(
        gpui_kit::component::menu::PopupMenuItem::new(label).on_click(move |_, window, cx| {
            if let Some((_, workspace)) = workspaces::by_id(workspaces::id(window), cx) {
                workspace.update(cx, |workspace, cx| {
                    workspace.detach_or_reattach(PanelId::from(entity), window, cx)
                });
            }
        }),
    )
}
