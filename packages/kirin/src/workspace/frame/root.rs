//! The view of a main window.
//!
//! It stacks the title bar, the banners, the dock or welcome screen, and the status bar, with
//! overlays floating above them.

use zgui::prelude::*;
use zgui::reactive::RenderEffect;
use zgui_ui::prelude::*;

use super::Workspace;
use crate::widgets::dialogs::FormHostProps;
use crate::widgets::dialogs::ModalHostProps;
use crate::widgets::window::{NATIVE_FRAME, WindowFrameProps};
use crate::workspace::chrome::{BannersProps, RegisterToastsProps, StatusBarProps, TitleBarProps};
use crate::workspace::dock_host::DockViewProps;
use crate::workspace::file_drop::DropOverlayProps;
use crate::workspace::palette::PaletteProps;
use crate::workspace::panel_movement::MovePanelDialogProps;
use crate::workspace::prompt::PromptDialogProps;
use crate::workspace::welcome::WelcomeProps;
use crate::workspace::workspaces::Workspaces;

#[component]
pub fn WorkspaceRoot(workspace: Workspace) -> impl IntoView {
    let workspaces = Workspaces::get();
    let window = use_window();
    let frame = workspace.frame;
    crate::workspace::chrome::install_sheet();
    frame.handle.set_value(Some(window.clone()));
    let attached = crate::workspace::chrome::attach_window(frame, &window);
    on_cleanup_local(move || drop(attached));

    // Closing the window from the desktop asks about its project like the title bar's ×.
    let guard = on_close_request(move || {
        crate::workspace::projects::close_window(workspace);
        CloseResponse::Veto
    });
    let guard = StoredValue::new_local(Some(guard));
    on_cleanup_local(move || guard.set_value(None));

    let focus = {
        let window = window.clone();
        RenderEffect::new(move |_| {
            if window.focused().get() {
                workspaces.focused.set(Some(workspace.key));
            }
        })
    };
    on_cleanup_local(move || drop(focus));

    let title = crate::workspace::tabs::window_title_effect(workspace);
    on_cleanup_local(move || drop(title));

    let root = NodeRef::new();
    let keys = crate::workspace::keys::handler(frame, root);
    let focus_kept = crate::workspace::keys::keep_focus(root);
    on_cleanup_local(move || drop(focus_kept));
    let showing_dock = move || workspace.has_views();
    // In full screen on macOS, the menus are in the system menubar and the window buttons are gone,
    // so the title bar would hold only the wordmark.
    let should_show_titlebar = move || !(NATIVE_FRAME && window.fullscreen().get().is_some());

    view! {
        Toaster(corner = ToastCorner::BottomRight) {
            RegisterToasts()
            ModalHost()
            FormHost()
            WindowFrame {
                column(
                    class = "kirin-window__body",
                    node_ref = root,
                    tabindex = Focus::Programmatic,
                    on:key_down = keys,
                    on:pointer_enter = move |ev| crate::workspace::detached::heard(workspaces, frame, ev.position.x.0, ev.position.y.0),
                    on:pointer_move = move |ev| crate::workspace::detached::heard(workspaces, frame, ev.position.x.0, ev.position.y.0),
                    on:drag_enter = move |_| frame.dragging.set(true),
                    on:drag_leave = move |_| frame.dragging.set(false),
                    on:drop = move |event| {
                        frame.dragging.set(false);
                        crate::workspace::file_drop::dropped(workspace, event.paths.clone());
                    }
                ) {
                    if move || should_show_titlebar() {
                        TitleBar(workspace = workspace)
                    }
                    Banners(workspace = workspace)
                    box(class = "kirin-content") {
                        if move || showing_dock() {
                            DockView(frame = frame)
                        } else {
                            Welcome(workspace = workspace)
                        }
                    }
                    // Everything the status bar shows belongs to a program view, so the welcome
                    // screen goes without it.
                    if move || showing_dock() {
                        StatusBar(workspace = workspace)
                    }
                    Palette(frame = frame)
                    PromptDialog(frame = frame)
                    MovePanelDialog(workspace = workspace)
                    DropOverlay(frame = frame)
                }
            }
        }
    }
}
