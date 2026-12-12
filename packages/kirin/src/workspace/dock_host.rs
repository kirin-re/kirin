//! Connects a window's [`zdock`] dock to Kirin's panels.
//!
//! The dock only knows panels by id. This host supplies each tab's title, tooltip and menu items,
//! mounts each panel's view, and decides what closing, focusing or dragging a panel out of the
//! window does.

use std::collections::HashMap;
use std::rc::Rc;

use crate::state::App;
use zdock::{DockAreaProps, DockHost, PanelId};
use zgui::prelude::*;

use crate::Boxed;
use zgui_ui::prelude::*;

use crate::widgets::window::{Side, WindowControlsProps};
use crate::workspace::frame::Frame;
use crate::workspace::workspaces::Workspaces;

/// The element each panel's content is mounted in, across all windows.
///
/// Key handling uses it to check whether focus is inside a program view. Work that has to wait for
/// a panel to mount or unmount tracks it.
#[derive(Copy, Clone)]
pub struct Mounts(RwSignal<HashMap<PanelId, NodeRef>, LocalStorage>);

impl Mounts {
    /// Returns the registry, provided above every window by `provide_mounts`.
    pub fn get() -> Self {
        expect_context::<Self>()
    }

    /// Returns the panel whose content holds `node`.
    pub fn panel_holding(self, node: NodeId) -> Option<PanelId> {
        self.0
            .with_untracked(|m| m.iter().find(|(_, r)| r.contains(node)).map(|(id, _)| *id))
    }

    /// Returns the element that the content of `panel` is mounted in. This read is tracked.
    pub fn content(self, panel: PanelId) -> Option<NodeRef> {
        self.0.with(|m| m.get(&panel).copied())
    }
}

/// Provides the registry of mounted panels. Call it once, above every window.
pub fn provide_mounts() {
    provide_context(Mounts(RwSignal::new_local(HashMap::new())));
}

/// Shows the dock of `frame`, with Kirin's panels.
#[component]
pub fn DockView(frame: Frame) -> impl IntoView {
    let mut host = host(frame);
    if frame.is_detached() {
        // No title bar: the tab bars move the window (pressing twice maximizes), and the window
        // buttons sit in the top corners of the dock.
        let window = use_window();
        let mover = Rc::new(window.move_drag_handler());
        host = host
            .with_bar_pressed(move |ev| mover(ev))
            .with_start_corner(move || {
                let close = UnsyncCallback::new(move |()| crate::workspace::detached::close(frame));
                AnyView::new(view! { WindowControls(side = Side::Start, on_close = close) })
            })
            .with_end_corner(move || {
                let close = UnsyncCallback::new(move |()| crate::workspace::detached::close(frame));
                AnyView::new(view! { WindowControls(side = Side::End, on_close = close) })
            });
    }
    let host = Rc::new(host);
    view! {
        DockArea(
            dock = frame.dock,
            host = host,
            class = "kirin-dock"
        )
    }
}

fn host(frame: Frame) -> DockHost {
    let app = App::get();
    let mounts = Mounts::get();
    DockHost::new(
        move |id| title(id),
        move |id| content(mounts, id),
        crate::workspace::projects::close_panel,
    )
    .with_tooltip(move |id| app.panels.spec_of(id).and_then(|spec| (spec.tooltip)(id)))
    .with_detail(crate::workspace::tabs::detail)
    .with_modified(crate::workspace::tabs::modified)
    .with_menu(move |id| menu(frame, id))
    .with_closable(move |id| closable(id))
    .with_activated(move |id| focus_content(frame, mounts, id))
    .with_focused(move |id| focused(frame, id))
    .with_dropped_outside(move |id, at| crate::workspace::detached::dropped_outside(frame, id, at))
}

/// Returns a panel's tab title.
pub fn title(id: PanelId) -> String {
    let app = App::get();
    match app.panels.spec_of(id) {
        Some(spec) => (spec.title)(id),
        None => "Panel".into(),
    }
}

fn content(mounts: Mounts, id: PanelId) -> AnyView {
    let app = App::get();
    let mounted = NodeRef::new();
    mounts.0.update(|m| {
        m.insert(id, mounted);
    });
    on_cleanup_local(move || {
        mounts.0.try_update(|m| {
            if m.get(&id).is_some_and(|r| *r == mounted) {
                m.remove(&id);
            }
        });
    });
    let body = match app.panels.spec_of(id) {
        Some(spec) => (spec.view)(id),
        None => crate::workspace::panel_kinds::missing(id),
    };
    view! {
        box(class = "kirin-panel", node_ref = mounted) {{body}}
    }
    .boxed()
}

/// Moves keyboard focus into the content of panel `id` once it is mounted and laid out.
///
/// In a program view the listing takes focus. In other panels the first focusable element does.
/// A panel that never mounts is waited for until its window closes.
fn focus_content(frame: Frame, mounts: Mounts, id: PanelId) {
    // Read here, inside the window. The task does not run in the window's scope.
    let host = zgui::view::current_host();
    let timers = Timers::current().expect("a panel activates inside its window");
    Workspaces::get().spawn(frame.own, async move {
        crate::state::tasks::until(move || {
            mounts.content(id).is_some_and(|node| node.get().is_some())
        })
        .await;
        // Only laid-out elements take focus, and a tab that was hidden is laid out by the frame
        // after the one that shows it. A frame callback runs before that frame's flush, so this
        // task resumes after the layout.
        let (laid_out, next_frame) = futures_channel::oneshot::channel();
        let _requested = timers.request_frame(move |_| {
            let _ = laid_out.send(());
        });
        let _ = next_frame.await;
        if let Some(model) = crate::panels::program::model(id) {
            model.focus();
            return;
        }
        let Some(node) = mounts.0.with_untracked(|m| m.get(&id).copied()) else {
            return;
        };
        // Focus already inside it (a click there) stays where it is.
        let inside = host
            .and_then(|host| host.focused().get_untracked())
            .is_some_and(|focused| node.contains(focused));
        if !inside {
            node.focus_move(zgui::view::FocusMove::First);
        }
    });
}

/// Returns true if panel `id` shows a close button.
///
/// The welcome panel and a decompiler with an unsaved edit have no close button. Neither does the
/// only panel of a detached window, because the window's own close button closes it.
fn closable(id: PanelId) -> bool {
    let app = App::get();
    app.panels.kind(id) != Some(crate::workspace::panel_kinds::WELCOME)
        && !app.hub.annotation_drafts.with(|d| d.contains(&id))
}

fn menu(frame: Frame, id: PanelId) -> AnyView {
    let app = App::get();
    // While its edit is open, a decompiler cannot move or close.
    if app
        .hub
        .annotation_drafts
        .with_untracked(|d| d.contains(&id))
    {
        return view! {
            MenuItem(disabled = true) {"Save or cancel the edit first"}
        }
        .boxed();
    }
    let own = app
        .panels
        .spec_of(id)
        .and_then(|spec| spec.menu)
        .map(|menu| menu(id));
    let (label, detach) = if frame.is_detached() {
        ("Reattach panel", false)
    } else {
        ("Detach panel", true)
    };
    let choose = UnsyncCallback::new(move |()| {
        if detach {
            crate::workspace::detached::detach(frame, id);
        } else {
            crate::workspace::detached::reattach(frame, id);
        }
    });
    view! {
        {own.map(|own| view! { {own} MenuSeparator() })}
        MenuItem(on_select = choose) {{label}}
    }
    .boxed()
}

fn focused(frame: Frame, id: PanelId) {
    let app = App::get();
    if app.panels.kind(id) == Some(crate::workspace::panel_kinds::PROGRAM) {
        app.hub.sources.update(|s| s.activate_program(id));
    }
    Workspaces::get().focused.set(Some(frame.main));
}
