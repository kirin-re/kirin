//! Connection between the zdock dock of a window and the panels of Kirin.
//!
//! zdock identifies panels only by their IDs. This host supplies the title, tooltip, and menu of
//! each tab, mounts the view of each panel, and sets what happens when a panel is closed, focused,
//! or dragged out of the window.

use std::collections::HashMap;
use std::rc::Rc;

use crate::state::App;
use zdock::{DockAreaProps, DockHost, PanelId};
use zgui::prelude::*;

use crate::Boxed;
use zgui_ui::prelude::*;

use crate::widgets::window::{Side, WindowControlsProps};
use crate::workspace::dock::workspaces::Workspaces;
use crate::workspace::frame::Frame;

/// Registry of the element that contains the content of each mounted panel. All windows use it.
///
/// Key handling uses it to find which panel received a key press. Code waiting for a panel
/// to mount or unmount reads it with tracking.
#[derive(Copy, Clone)]
pub struct Mounts(RwSignal<HashMap<PanelId, NodeRef>, LocalStorage>);

impl Mounts {
    /// Returns the registry, which `provide_mounts` provides above every window.
    pub fn get() -> Self {
        expect_context::<Self>()
    }

    /// Returns the panel whose content contains `node`.
    pub fn panel_holding(self, node: NodeId) -> Option<PanelId> {
        self.0
            .with_untracked(|m| m.iter().find(|(_, r)| r.contains(node)).map(|(id, _)| *id))
    }

    /// Returns the element that contains the content of `panel`, or `None` if the panel is not
    /// mounted.
    ///
    /// The read is tracked, so a reactive scope runs again when the panel mounts or unmounts.
    pub fn content(self, panel: PanelId) -> Option<NodeRef> {
        self.0.with(|m| m.get(&panel).copied())
    }
}

/// Provides the registry of mounted panels. Call this once, above every window.
pub fn provide_mounts() {
    provide_context(Mounts(RwSignal::new_local(HashMap::new())));
}

/// Shows the dock of `frame` with Kirin's panels.
#[component]
pub fn DockView(frame: Frame) -> impl IntoView {
    let mut host = host(frame);
    if frame.is_detached() {
        // A detached window has no title bar. The tab bars move the window, and a double press on
        // one runs the double-click action of the title bar. The window buttons are in the corners.
        let window = use_window();
        let mover = Rc::new(window.move_drag_handler());
        host = host
            .with_bar_pressed(move |ev| mover(ev))
            .with_start_corner(move || {
                let close =
                    UnsyncCallback::new(move |()| crate::workspace::dock::detached::close(frame));
                AnyView::new(view! { WindowControls(side = Side::Start, on_close = close) })
            })
            .with_end_corner(move || {
                let close =
                    UnsyncCallback::new(move |()| crate::workspace::dock::detached::close(frame));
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
        crate::workspace::session::projects::close_panel,
    )
    .with_tooltip(move |id| {
        app.panels
            .tracked_kind(id)
            .and_then(|kind| app.panels.spec(kind))
            .and_then(|spec| (spec.tooltip)(id))
    })
    .with_detail(crate::workspace::dock::tabs::detail)
    .with_modified(crate::workspace::dock::tabs::modified)
    .with_menu(move |id| menu(frame, id))
    .with_add_menu(move |id| add_menu(frame, id))
    .with_closable(move |id| closable(id))
    .with_activated(move |id| focus_content(frame, mounts, id))
    .with_focused(move |id| focused(frame, id))
    .with_dropped_outside(move |id, at| {
        crate::workspace::dock::detached::dropped_outside(frame, id, at)
    })
}

/// Returns the tab title of a panel.
///
/// Falls back to "Panel" if no specification is registered for `id`.
pub fn title(id: PanelId) -> String {
    let app = App::get();
    match app
        .panels
        .tracked_kind(id)
        .and_then(|kind| app.panels.spec(kind))
    {
        Some(spec) => (spec.title)(id),
        None => tr!("panel-unknown"),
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
    let active_kind = Memo::new(move |_| {
        let kind = app.panels.tracked_kind(id)?;
        app.panels.spec(kind).map(|_| kind)
    });
    view! {
        box(class = "kirin-panel", node_ref = mounted) {
            {move || {
                let spec = active_kind
                    .get()
                    .and_then(|kind| app.panels.spec_untracked(kind));
                match spec {
                    Some(spec) => (spec.view)(id),
                    None => crate::workspace::dock::panel_kinds::missing(id),
                }
            }}
        }
    }
    .boxed()
}

/// Moves keyboard focus into the content of panel `id` once it is mounted and laid out.
///
/// In a program view, the listing takes focus. In other panels, the first focusable element takes
/// it. If the panel never mounts, the task waits until the window closes.
fn focus_content(frame: Frame, mounts: Mounts, id: PanelId) {
    // The host is read here, inside the window, because the spawned task runs outside the scope of
    // the window.
    let host = zgui::view::current_host();
    let timers = Timers::current().expect("a panel activates inside its window");
    Workspaces::get().spawn(frame.own, async move {
        crate::state::tasks::until(move || {
            mounts.content(id).is_some_and(|node| node.get().is_some())
        })
        .await;
        // Only laid-out elements can take focus. A tab that was hidden is laid out by the frame
        // after the one that shows it. A frame callback runs before the flush of that frame, so
        // this task resumes after the layout.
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
        // If a click already placed focus inside the panel, the focus stays there.
        let inside = host
            .and_then(|host| host.focused().get_untracked())
            .is_some_and(|focused| node.contains(focused));
        if !inside {
            node.focus_move(zgui::view::FocusMove::First);
        }
    });
}

/// Returns `true` if panel `id` shows a close button.
///
/// The welcome panel and a decompiler with an unsaved edit have no close button.
fn closable(id: PanelId) -> bool {
    let app = App::get();
    app.panels.kind(id) != Some(crate::workspace::dock::panel_kinds::WELCOME)
        && !app.hub.annotation_drafts.with(|d| d.contains(&id))
}

fn menu(frame: Frame, id: PanelId) -> AnyView {
    let app = App::get();
    // A decompiler cannot move or close while its edit is open, so its menu shows only the reason.
    if app
        .hub
        .annotation_drafts
        .with_untracked(|d| d.contains(&id))
    {
        return view! {
            MenuItem(disabled = true) {{tr!("finish-decompiler-edit")}}
        }
        .boxed();
    }
    let own = app
        .panels
        .spec_of(id)
        .and_then(|spec| spec.menu)
        .map(|menu| menu(id));
    if app.panels.kind(id) == Some(crate::workspace::dock::panel_kinds::WELCOME) {
        return view! { {own} }.boxed();
    }
    let (label, detach) = if frame.is_detached() {
        (tr!("workspace-reattach-panel"), false)
    } else {
        (tr!("workspace-detach-panel"), true)
    };
    let choose = UnsyncCallback::new(move |()| {
        if detach {
            crate::workspace::dock::detached::detach(frame, id);
        } else {
            crate::workspace::dock::detached::reattach(frame, id);
        }
    });
    view! {
        {own.map(|own| view! { {own} MenuSeparator() })}
        MenuItem(on_select = choose) {{label}}
    }
    .boxed()
}

fn add_menu(frame: Frame, target: PanelId) -> AnyView {
    let workspace = Workspaces::get().workspace_untracked(frame.main);
    let active_program = workspace.and_then(|w| {
        w.active_view_untracked()
            .or_else(|| w.views().into_iter().next())
    });
    let open_terminal = UnsyncCallback::new(move |()| {
        crate::panels::terminal::add_in(frame, target);
    });
    let Some(source) = active_program else {
        return view! {
            MenuItem(on_select = open_terminal) {{tr!("panel-terminal")}}
        }
        .boxed();
    };

    let open_program_view = UnsyncCallback::new(move |()| {
        crate::panels::program::duplicate_in(frame, target, source);
    });
    let open_decompiler = UnsyncCallback::new(move |()| {
        crate::panels::decompiler::add_in(frame, target);
    });
    let open_inventory = UnsyncCallback::new(move |()| {
        crate::panels::bound::add_in(&crate::panels::inventory::kind(), frame, target);
    });
    let open_context = UnsyncCallback::new(move |()| {
        crate::panels::bound::add_in(&crate::panels::context::kind(), frame, target);
    });
    let open_stack_frame = UnsyncCallback::new(move |()| {
        crate::panels::bound::add_in(&crate::panels::stack_frame::kind(), frame, target);
    });
    let open_call_graph = UnsyncCallback::new(move |()| {
        crate::panels::bound::add_in(&crate::panels::call_graph::kind(), frame, target);
    });
    let open_references = UnsyncCallback::new(move |()| {
        crate::panels::bound::add_in(&crate::panels::references::kind(), frame, target);
    });
    let open_memory_regions = UnsyncCallback::new(move |()| {
        crate::panels::bound::add_in(&crate::panels::memory_regions::kind(), frame, target);
    });
    let open_types = UnsyncCallback::new(move |()| {
        crate::panels::bound::add_in(&crate::panels::types::kind(), frame, target);
    });
    let open_strings = UnsyncCallback::new(move |()| {
        crate::panels::bound::add_in(&crate::panels::strings::kind(), frame, target);
    });

    view! {
        MenuItem(on_select = open_program_view) {{tr!("panel-program-view")}}
        MenuItem(on_select = open_decompiler) {{tr!("panel-decompiler")}}
        MenuSeparator()
        MenuItem(on_select = open_inventory) {{tr!("panel-inventory")}}
        MenuItem(on_select = open_context) {{tr!("panel-context")}}
        MenuItem(on_select = open_stack_frame) {{tr!("panel-stack-frame")}}
        MenuItem(on_select = open_call_graph) {{tr!("panel-call-graph")}}
        MenuItem(on_select = open_references) {{tr!("panel-references")}}
        MenuSeparator()
        MenuItem(on_select = open_memory_regions) {{tr!("panel-memory-regions")}}
        MenuItem(on_select = open_types) {{tr!("panel-types")}}
        MenuItem(on_select = open_strings) {{tr!("panel-strings")}}
        MenuSeparator()
        MenuItem(on_select = open_terminal) {{tr!("panel-terminal")}}
    }
    .boxed()
}

fn focused(frame: Frame, id: PanelId) {
    let app = App::get();
    if app.panels.kind(id) == Some(crate::workspace::dock::panel_kinds::PROGRAM) {
        app.hub.sources.update(|s| s.activate_program(id));
    }
    Workspaces::get().focused.set(Some(frame.main));
}
