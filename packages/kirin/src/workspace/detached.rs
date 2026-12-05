//! Detached windows: secondary windows holding panels moved out of a main
//! window (Detach panel, or a tab dragged out of its window), as VS Code's
//! auxiliary windows hold
//! editors. A detached window belongs to one main window. Its panels count
//! as that window's (`workspaces::id` answers the main window's id, so a
//! detached decompiler follows the program view in the main window), its
//! commands run through that window's workspace, and closing it closes
//! its panels. It has its own dock, so panels tab and split in it as
//! anywhere else. The session saves it with its main window.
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
    /// Where the left button went down on a detached window's tab bar,
    /// until it moves the window or is released.
    static PRESS: Cell<Option<Point<Pixels>>> = const { Cell::new(None) };
    /// Where the last press on a panel's handle was, for the title area it
    /// bubbles to (a press in a main window has none, so it is matched).
    static ON_HANDLE: Cell<Option<Point<Pixels>>> = const { Cell::new(None) };
    /// Set while a panel is taken out of one dock for another, so it does
    /// not act as closed (a program view would close its source).
    static MOVING: Cell<bool> = const { Cell::new(false) };
    /// The panel a tab drag carries and where the pointer last moved in
    /// the drag's window, while it moves.
    static DRAGGING: Cell<Option<(PanelId, Point<Pixels>)>> = const { Cell::new(None) };
    /// Each tab group's bounds as last painted, by window (its own id) and
    /// node: where a panel dropped from another window lands.
    static GROUPS: RefCell<HashMap<(u64, NodeId), Bounds<Pixels>>> = RefCell::default();
}

/// The width macOS's window buttons take at the top left, as the kit's
/// title bar leaves them (at 9 px, three 14 px buttons 6 px apart).
const TRAFFIC_LIGHTS: Pixels = px(72.);

/// The window buttons beside a detached window's tab bars, in the order
/// and on the side the desktop asks for, those the window manager offers:
/// none when it draws its own decorations. Beside `tabs` they continue the
/// tab strip's background and bottom border.
pub fn window_buttons(left: bool, tabs: bool, window: &Window, cx: &App) -> Option<AnyElement> {
    // macOS draws its own buttons (the traffic lights) over the top left
    // corner, where the left group leaves room for them; none in fullscreen.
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
                // Not a press on the title area: it would move the window.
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

/// The tab groups of `dock`, a detached window's, beside which its window
/// buttons sit: the top right one and the top left one. A zoomed group
/// fills the window, so it holds both; an open side dock holds its side's.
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

/// The group at the top right (`right`) or top left of a layout.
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

/// Lets a tab dragged out of the window `root` draws be dropped outside
/// it: on another window of the same main window (into the tab group
/// under the pointer, else where its kind goes), or anywhere else into a
/// new detached window. Wayland keeps a drag's pointer events with the
/// window it began in, so the release is still this window's, even over a
/// window above it; the window under the pointer learns it has the
/// pointer only after.
pub fn drag_out(root: Div) -> Div {
    root.on_drag_move::<DragPanel>(|event, _, cx| {
        DRAGGING.set(Some((event.drag(cx).panel(), event.event.position)));
    })
    .capture_any_mouse_up(|event, window, cx| released(event, false, window, cx))
    .on_mouse_up_out(MouseButton::Left, |event, window, cx| {
        released(event, true, window, cx)
    })
}

/// A left release in a window, `outside` its bounds or not, which may end
/// a tab drag.
fn released(event: &MouseUpEvent, outside: bool, window: &mut Window, cx: &mut App) {
    if event.button != MouseButton::Left {
        return;
    }
    let Some((panel, last)) = DRAGGING.take() else {
        return;
    };
    // The release must end this very drag: a stale record is from an
    // earlier one dropped elsewhere.
    if !cx.has_active_drag() || last != event.position {
        return;
    }
    let source = window.window_handle();
    let Some((_, workspace)) = workspaces::by_id(workspaces::id(window), cx) else {
        return;
    };
    let workspace = workspace.downgrade();
    cx.spawn(async move |cx| {
        // The window under the pointer learns it has it only after the
        // release: at once on most compositors, at the next motion on
        // others (Smithay's). Wait until another window has the pointer or
        // this one lost it, half a second at most.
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

/// Finishes a tab drag released in the window `source` (`outside` its
/// bounds or not): onto another of its main window's windows if the
/// pointer is in one now, else, released outside, into a new window. One
/// released inside and over none of them was the dock's to drop.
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
    // A detached window's only panel dropped on no window of its own stays:
    // its window moves by the tab bar.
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

/// A main window and its detached windows, with their docks.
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

/// Whether `panel` may leave its window: the kinds whose menu offers it.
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

/// The tab group of `dock` under `position` in its window, if any.
fn group_at(
    dock: &Entity<DockArea>,
    position: Point<Pixels>,
    window: &Window,
    cx: &App,
) -> Option<NodeId> {
    let own = workspaces::own_id(window);
    let dock = dock.read(cx);
    // A closed dock's groups are not on screen.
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
        // Groups since removed or merged are forgotten.
        groups.retain(|(window, node), _| *window != own || live(*node));
        groups
            .iter()
            .find(|((window, _), bounds)| *window == own && bounds.contains(&position))
            .map(|((_, node), _)| *node)
    })
}

/// A detached window's tab bar, which serves as its title bar: dragging
/// it moves the window, double-clicking it maximizes, and a right click
/// opens the window menu. A press on a panel's handle (a tab, or the title
/// of a panel alone in its group: `handle_pressed`) drags the panel
/// instead, and buttons prevent the default. The move starts in the
/// capture phase, ahead of the dock's own drag of a lone panel's header,
/// which spans all of it.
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
                        // GPUI starts a drag past 2 px, after this.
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

/// Marks the left press now dispatching as one on a panel's handle, which
/// drags the panel rather than moving a detached window. Called by the
/// handle before the title area sees the press.
pub fn handle_pressed(event: &MouseDownEvent) {
    ON_HANDLE.set(Some(event.position));
}

/// Whether the panel being removed is moving to another window, not closing.
pub fn moving() -> bool {
    MOVING.get()
}

/// Every open detached window.
#[derive(Default)]
struct Hosts(Vec<(AnyWindowHandle, WeakEntity<Host>)>);
impl Global for Hosts {}

/// A detached window's root.
pub struct Host {
    /// The main window it belongs to.
    owner_id: u64,
    workspace: WeakEntity<Workspace>,
    handle: AnyWindowHandle,
    pub(crate) dock: Entity<DockArea>,
    _skin: Rc<DockSkin>,
    focus: FocusHandle,
    /// The window's size, as last rendered, for the session.
    size: (f32, f32),
    title: String,
    /// Set once it has begun closing, so it closes once.
    closing: bool,
    /// Redraws for the command palette it shows.
    palette: Option<(EntityId, Subscription)>,
}

/// Opens a detached window of `owner`'s holding `panels`, or the panels
/// of a saved one (`state`). Later, from a task: a window cannot open while
/// another updates, nor from effects flushed inside a platform callback
/// (Wayland's state is borrowed there).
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
            // The panels go back where they came from rather than vanish.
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
    // From a task, as `open`: this can follow a window's close callback.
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

/// Takes `panel` out of `dock` without closing it, for another dock.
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

/// Removes a panel of any of Kirin's kinds: the dock removes panels by
/// their entity's type.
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

/// The panels a dock holds, in region order.
pub fn panels(dock: &DockArea) -> Vec<PanelId> {
    PLACEMENTS
        .iter()
        .filter_map(|&placement| dock.layout(placement))
        .flat_map(|tree| tree.panels().collect::<Vec<_>>())
        .collect()
}

/// The detached window with id `window`, if it is one.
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

/// The detached windows of the main window with id `owner`.
pub fn of(owner: u64, cx: &App) -> Vec<(AnyWindowHandle, Entity<Host>)> {
    hosts(cx)
        .into_iter()
        .filter(|(_, host)| host.read(cx).owner_id == owner)
        .collect()
}

/// The saved state of `owner`'s detached windows.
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

/// Closes `owner`'s detached windows with their panels, as their main
/// window closes: what they show closes with it.
pub fn close_all(owner: u64, cx: &mut App) {
    for (handle, host) in of(owner, cx) {
        host.update(cx, |host, _| host.closing = true);
        let _ = handle.update(cx, |_, window, _| window.remove_window());
    }
}

/// Closes the detached `window` with its panels, as closing each would:
/// a project whose last view it holds asks about unsaved changes first,
/// and Cancel keeps the rest open. The window closes once empty.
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
    // A program view's unsaved edits are settled first, as on its tab.
    if program && !crate::panel_hub::allow_discarding_views(window, cx) {
        return;
    }
    workspace.update(cx, |workspace, cx| {
        workspace.close_detached(dock, ids, window, cx)
    });
}

/// Moves every detached window's panels of `workspace`'s main window into
/// it and closes those windows, before its layout is reset: a reset
/// arranges all of the window's panels.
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

impl Host {
    fn new(
        owner_id: u64,
        workspace: WeakEntity<Workspace>,
        state: Option<workspaces::DetachedState>,
        panels: Vec<Panel>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // First: its panels register under the main window as they arrive.
        let own = workspaces::own_id(window);
        workspaces::set_owner(own, Some(owner_id));
        crate::themes::apply(Some(window), cx);
        cx.observe_window_appearance(window, |_, window, cx| {
            crate::themes::apply(Some(window), cx);
            cx.notify();
        })
        .detach();
        // While active, it gives the macOS menubar its main window's menus.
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
                // A window left without panels has nothing to show.
                if self::panels(dock.read(cx)).is_empty() && !this.closing {
                    this.closing = true;
                    window.defer(cx, |window, _| window.remove_window());
                }
                workspaces::save_session(cx);
            },
        )
        .detach();
        // The command palette it shows is the main window's workspace's.
        if let Some(workspace) = workspace.upgrade() {
            cx.observe(&workspace, |_, _, cx| cx.notify()).detach();
        }
        cx.observe(&crate::panel_hub::hub(cx), |_, _, cx| cx.notify())
            .detach();
        // Closed by the compositor: as by its close button, which may ask
        // first, so the window closes itself once empty. From a task, as
        // windows open: a prompt cannot open inside a platform callback.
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

    /// Runs a command for this window, through its main window's workspace.
    fn run(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(workspace) = self.workspace.upgrade() {
            workspace.update(cx, |workspace, cx| {
                workspace.execute_command(id, window, cx)
            });
        }
    }

    /// Names the window after its active panel and project.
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
        // Commands run in the main window's workspace: it says which can
        // run, and while this window is active its menus are the system's.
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
            // No title bar: its tab bars move the window (`title_area`).
            .child(div().flex_1().min_h_0().child(self.dock.clone()))
            .children(palette)
    }
}

impl Workspace {
    /// Takes a panel back from a detached window: a program view into the
    /// middle, others into the sidebar their kind opens in.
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

    /// Selects and focuses a program view, in whichever of this window's
    /// windows holds it; `then` runs on it there first (navigation).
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

    /// The dock holding `panel`: this window's or one of its detached
    /// windows', with that window.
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

    /// Closes the panels `ids` of a detached window's `dock`, last first,
    /// each as its tab's close button would.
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

    /// Detach panel: the focused panel of `window` into a new detached
    /// window, or back to this main window when `window` is detached.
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

    /// Moves `panel`, in `window`'s own dock, to a new detached window, or
    /// back to this main window when `window` is a detached one.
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

/// Adds Detach panel (Reattach panel in a detached window) to the menu of
/// the panel `entity`.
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
