//! Detached windows, which hold panels moved out of a main window.
//!
//! A panel keeps running while it moves, and it still belongs to the main window's project. A
//! detached window has a dock of its own, so tabs and splits work inside it, and a slim header
//! instead of a title bar for moving it. Commands run in a detached window act on its main window
//! through `dispatch`.
//!
//! Closing a detached window closes its panels, and the Reattach panel item moves a panel back to
//! its main window. Reset layout moves every detached panel back before it resets.

use crate::state::App;
use crate::state::hub::WindowKey;
use crate::theme::ThemeRootProps;
use crate::widgets::alerts::Tone;
use kirin_app::navigation::PanelId;
use kirin_dock::{Dock, DockState, Place};
use zgui::prelude::*;
use zgui::reactive::RenderEffect;
use zgui_ui::prelude::*;

use crate::widgets::dialogs::FormHostProps;
use crate::widgets::dialogs::ModalHostProps;
use crate::widgets::window::WindowFrameProps;
use crate::workspace::chrome::RegisterToastsProps;
use crate::workspace::dock_host::DockViewProps;
use crate::workspace::frame::{Frame, Workspace};
use crate::workspace::palette::PaletteProps;
use crate::workspace::prompt::{Decision, Prompt, PromptDialogProps};
use crate::workspace::session::{DetachedState, Layout};
use crate::workspace::workspaces::Workspaces;

/// A detached window.
#[derive(Copy, Clone)]
pub struct Detached {
    pub frame: Frame,
}

impl Detached {
    /// Returns the window's state for the session file.
    pub fn state(self) -> DetachedState {
        let (width, height) = self.frame.size.get();
        DetachedState {
            width,
            height,
            layout: Layout::of(self.frame.dock),
        }
    }
}

const DEFAULT_SIZE: (f32, f32) = (640.0, 480.0);

/// Opens a detached window of `main` holding `dock`'s layout.
fn open(main: Workspace, state: DockState, size: (f32, f32)) -> Option<Detached> {
    let workspaces = Workspaces::get();
    let key = workspaces.mint();
    let detached = workspaces.own(key, || Detached {
        frame: Frame::new(key, main.key, Dock::new(state), size),
    });
    workspaces.detached.update(|d| d.push(detached));
    let windows = App::get().dialogs.registry()?;
    // The tab bars are the top bar of a detached window. Their height is `.kd-strip` in
    // kirin-dock's dock.css.
    let options = crate::widgets::window::options("Kirin")
        .with_title_buttons(crate::widgets::window::title_buttons(30.0))
        .with_application_id("kirin")
        .with_size(size.0.max(240.0), size.1.max(160.0))
        .with_min_size(240.0, 160.0);
    let handle = windows.open(
        options,
        move || view! { ThemeRoot { DetachedRoot(detached = detached) } },
    );
    detached.frame.handle.set_value(Some(handle));
    Some(detached)
}

/// Restores a detached window of the session.
pub fn restore(main: Workspace, state: DetachedState) {
    let size = (state.width, state.height);
    let Some(detached) = open(main, DockState::new(), size) else {
        return;
    };
    if let Err(error) = state.layout.restore_into(detached.frame.dock) {
        Workspaces::get().session.set_writable(false);
        main.warn(
            "layout",
            "Layout not restored",
            format!("Could not restore a detached window: {error}"),
        );
        remove(detached.frame);
        return;
    }
    for panel in detached.frame.dock.panels() {
        crate::workspace::shell::placed(panel, main.key);
    }
    if detached.frame.dock.panels().is_empty() {
        remove(detached.frame);
    }
}

/// Moves panel `id` out of `frame`'s window into a new detached window of the same main window.
pub fn detach(frame: Frame, id: PanelId) {
    let workspaces = Workspaces::get();
    let Some(main) = workspaces.workspace_untracked(frame.main) else {
        return;
    };
    frame.dock.take(id);
    let state = DockState::new().with(id, Place::Center);
    if open(main, state, DEFAULT_SIZE).is_some() {
        crate::workspace::shell::placed(id, main.key);
        activate_moved(id);
    }
    if frame.is_detached() && frame.dock.panels().is_empty() {
        remove(frame);
    }
}

/// Opens panel `id`, which has no place yet, in a new detached window of main window `main`.
pub fn open_panel(main: WindowKey, id: PanelId) {
    let Some(main) = Workspaces::get().workspace_untracked(main) else {
        return;
    };
    if open(main, DockState::new().with(id, Place::Center), DEFAULT_SIZE).is_some() {
        crate::workspace::shell::placed(id, main.key);
    }
}

/// Detaches the focused panel of `frame`'s window.
pub fn detach_focused(frame: Frame) {
    match frame.dock.focused().filter(|p| frame.dock.contains(*p)) {
        Some(panel) => detach(frame, panel),
        None => frame.toast(Tone::Info, "Select a panel to detach first"),
    }
}

/// Moves panel `id` from detached window `frame` back to its main window.
///
/// Program views go to the center, and other panels go to the sidebar their kind opens in.
pub fn reattach(frame: Frame, id: PanelId) {
    let Some(main) = Workspaces::get().workspace_untracked(frame.main) else {
        return;
    };
    frame.dock.take(id);
    main.dock().insert(id, home(id));
    crate::workspace::shell::placed(id, main.key);
    activate_moved(id);
    if let Some(handle) = main.frame.handle() {
        handle.focus();
    }
    if frame.dock.panels().is_empty() {
        remove(frame);
    }
}

/// Makes a program view that has just moved the active view of its window.
fn activate_moved(id: PanelId) {
    let app = App::get();
    if app.panels.kind(id) == Some(crate::workspace::panel_kinds::PROGRAM) {
        app.hub.sources.update(|s| s.activate_program(id));
    }
}

/// Returns where panel `id` goes when it comes back to its main window.
fn home(id: PanelId) -> Place {
    match crate::workspace::layout::role_of(id).and_then(crate::workspace::layout::Role::side) {
        Some(side) => Place::Side(side),
        None => Place::Center,
    }
}

/// The time a tab released outside its window waits for another window to hear the pointer.
///
/// Wayland keeps a drag's events with the window it started in. The window under the pointer
/// learns of the drag only once the pointer enters it: at once on most compositors, and at the
/// next motion on some.
const LANDING_WAIT: std::time::Duration = std::time::Duration::from_millis(500);

/// Places a tab that was dragged out of `frame` and released outside it.
///
/// The tab joins the tab group under the pointer if the pointer is over another window of the same
/// main window. If no group is there, it goes to that window's default place for its kind. If the
/// pointer is not over any of those windows, the tab opens in a new detached window.
pub fn dropped_outside(frame: Frame, id: PanelId, _at: (f32, f32)) {
    let workspaces = Workspaces::get();
    let released = std::time::Instant::now();
    crate::state::tasks::run(async move {
        let mut waited = std::time::Duration::ZERO;
        while waited < LANDING_WAIT {
            // Each step reads the windows once, now; no zone is held across the sleep.
            let zone = zgui::reactive::enter_non_reactive_zone();
            let heard = workspaces
                .pointer
                .try_get_value()
                .flatten()
                .filter(|p| p.at > released && p.window != frame.own);
            if let Some(pointer) = heard
                && let Some(target) = workspaces.frame(pointer.window)
                && target.main == frame.main
            {
                move_into(frame, target, id, pointer.x, pointer.y);
                return;
            }
            drop(zone);
            let step = std::time::Duration::from_millis(20);
            crate::state::tasks::sleep(step).await;
            waited += step;
        }
        let _zone = zgui::reactive::enter_non_reactive_zone();
        if !frame.dock.contains(id) {
            return;
        }
        // A detached window's only panel stays: there is nothing to detach it from.
        if frame.is_detached() && frame.dock.panels().len() <= 1 {
            return;
        }
        detach(frame, id);
    });
}

/// Moves panel `id` from the window of `from` to the window of `target`, dropping it at `(x, y)` in
/// CSS pixels.
fn move_into(from: Frame, target: Frame, id: PanelId, x: f32, y: f32) {
    if !from.dock.contains(id) {
        return;
    }
    from.dock.take(id);
    if !target.dock.receive(id, x, y) {
        target.dock.insert(id, home(id));
    }
    crate::workspace::shell::placed(id, target.main);
    activate_moved(id);
    if let Some(handle) = target.handle() {
        handle.focus();
    }
    if from.is_detached() && from.dock.panels().is_empty() {
        remove(from);
    }
}

/// Moves every detached panel of `main` back into the main window, for Reset layout.
pub fn gather(main: Workspace) {
    for detached in Workspaces::get().detached_of(main.key) {
        for panel in detached.frame.dock.panels() {
            detached.frame.dock.take(panel);
            main.dock().insert(panel, home(panel));
        }
        remove(detached.frame);
    }
}

/// Closes detached window `frame`, like its close button does.
///
/// Each panel closes as if its tab were closed. If the window holds the last view of a project with
/// unsaved changes, the user is asked first, and choosing Cancel keeps the window open.
pub fn close(frame: Frame) {
    if crate::workspace::projects::drafts_block(frame) {
        return;
    }
    let app = App::get();
    let panels = frame.dock.panels();
    // A project whose every view is here, with unsaved changes, asks first.
    let images: Vec<String> = panels
        .iter()
        .filter_map(|id| {
            app.hub
                .contexts
                .with_untracked(|c| c.get(id).map(|c| c.program.image.clone()))
        })
        .collect();
    let asking = app.hub.projects.with_untracked(|projects| {
        images.iter().find_map(|image| {
            let project = projects.get(image)?;
            let elsewhere = app.hub.contexts.with_untracked(|c| {
                c.iter().any(|(id, context)| {
                    !panels.contains(id) && project.images.contains(&context.program.image)
                })
            });
            (!elsewhere && project.modified()).then(|| (image.clone(), project.title()))
        })
    });
    let Some((image, title)) = asking else {
        close_now(frame);
        return;
    };
    let Some(main) = Workspaces::get().workspace_untracked(frame.main) else {
        return;
    };
    frame.ask(Prompt::unsaved(
        format!("Save changes to {title}?"),
        "This window holds its last open view. Your changes are lost if you don't save them."
            .into(),
        "Save",
        move |decision| match decision {
            Decision::Save => {
                crate::workspace::projects::save_project(main, image.clone(), false, move |saved| {
                    if saved {
                        close_now(frame);
                    }
                })
            }
            Decision::Discard => {
                crate::project::files::close(&image);
                close_now(frame);
            }
            Decision::Cancel => {}
        },
    ));
}

fn close_now(frame: Frame) {
    for panel in frame.dock.panels() {
        crate::workspace::projects::remove_panel(panel);
    }
    remove(frame);
}

/// Removes detached window `frame` and disposes of its panels' remains.
pub fn remove(frame: Frame) {
    let workspaces = Workspaces::get();
    // Removing its last panel removes the window already.
    if !workspaces
        .detached
        .with_untracked(|d| d.iter().any(|d| d.frame.own == frame.own))
    {
        return;
    }
    // Out of the dock first, so no view reads a model being disposed.
    let panels = frame.dock.panels();
    for panel in &panels {
        frame.dock.remove(*panel);
    }
    crate::workspace::projects::after_unmount(move || {
        for panel in panels {
            crate::workspace::projects::forget(panel);
        }
    });
    workspaces
        .detached
        .update(|d| d.retain(|d| d.frame.own != frame.own));
    workspaces.close_and_dispose(frame.own, frame.handle());
}

/// Notes where window `frame` heard the pointer (see [`dropped_outside`]).
pub fn heard(workspaces: Workspaces, frame: Frame, x: f32, y: f32) {
    workspaces.heard_pointer(frame.own, x, y);
}

/// Shows a detached window: a slim header that moves the window, the dock, and what floats over it.
#[component]
fn DetachedRoot(detached: Detached) -> impl IntoView {
    let window = use_window();
    let frame = detached.frame;
    crate::workspace::chrome::install_sheet();
    frame.handle.set_value(Some(window.clone()));
    let attached = crate::workspace::chrome::attach_window(frame, &window);
    on_cleanup_local(move || drop(attached));
    let guard = on_close_request(move || {
        close(frame);
        CloseResponse::Veto
    });
    let guard = StoredValue::new_local(Some(guard));
    on_cleanup_local(move || guard.set_value(None));
    let focus = {
        let window = window.clone();
        RenderEffect::new(move |_| {
            if window.focused().get() {
                Workspaces::get().focused.set(Some(frame.main));
            }
        })
    };
    on_cleanup_local(move || drop(focus));
    // The main window's project, as its own title names it.
    let title_effect = {
        let window = window.clone();
        RenderEffect::new(move |_| {
            let title = Workspaces::get()
                .workspace(frame.main)
                .map_or_else(|| "Kirin".to_owned(), crate::workspace::tabs::window_title);
            window.set_title(title);
        })
    };
    on_cleanup_local(move || drop(title_effect));
    let root = NodeRef::new();
    let workspaces = Workspaces::get();
    let keys = crate::workspace::keys::handler(frame, root);
    let focus_kept = crate::workspace::keys::keep_focus(root);
    on_cleanup_local(move || drop(focus_kept));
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
                    on:pointer_enter = move |ev| heard(workspaces, frame, ev.position.x.0, ev.position.y.0),
                    on:pointer_move = move |ev| heard(workspaces, frame, ev.position.x.0, ev.position.y.0)
                ) {
                    box(class = "kirin-content") {
                        DockView(frame = frame)
                    }
                    Palette(frame = frame)
                    PromptDialog(frame = frame)
                }
            }
        }
    }
}
