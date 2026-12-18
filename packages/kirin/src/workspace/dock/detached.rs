//! Detached windows that panels can move into.
//!
//! A panel keeps running while it moves, and it still belongs to the project of its main window. A
//! detached window has a dock of its own, and tabs and splits work inside it. Its slim header
//! replaces the title bar and moves the window. Commands run in a detached window act on its main
//! window through `dispatch`.
//!
//! Closing a detached window closes its panels. The Reattach panel item moves a panel back to its
//! main window. Reset layout moves every detached panel back before it resets.

use crate::state::App;
use crate::state::hub::WindowKey;
use crate::theme::ThemeRootProps;
use crate::widgets::notifications::{NotificationToasterProps, Tone};
use kirin_app::navigation::PanelId;
use zdock::{Dock, DockState, Place};
use zgui::prelude::*;
use zgui::reactive::RenderEffect;

use crate::widgets::dialogs::ModalHostProps;
use crate::widgets::dialogs::{Decision, Prompt};
use crate::widgets::popover::PopoverHostProps;
use crate::widgets::window::WindowFrameProps;
use crate::workspace::dock::dock_host::DockViewProps;
use crate::workspace::dock::workspaces::Workspaces;
use crate::workspace::frame::{Frame, Workspace};
use crate::workspace::palette::PaletteProps;
use crate::workspace::session::{DetachedState, Layout};

/// Detached window.
#[derive(Copy, Clone)]
pub struct Detached {
    pub frame: Frame,
}

impl Detached {
    /// Returns the state of the window for the session file.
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

/// Opens a detached window of `main` with the dock layout `state`.
///
/// Returns `None` before the first window root has attached the window registry.
fn open(main: Workspace, state: DockState, size: (f32, f32)) -> Option<Detached> {
    let workspaces = Workspaces::get();
    let key = workspaces.mint();
    let detached = workspaces.own(key, || Detached {
        frame: Frame::new(key, main.key, Dock::new(state), size),
    });
    workspaces.detached.update(|d| d.push(detached));
    let windows = App::get().dialogs.registry()?;
    // On macOS, the window buttons are centred in a band as tall as the tab bars. The tab bars are
    // `.zd-strip` in zdock's dock.css, which are 30 px high.
    let options = crate::widgets::window::options("Kirin")
        .with_title_buttons(crate::widgets::window::title_buttons(30.0))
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
            &tr!("workspace-layout-not-restored"),
            tr!("workspace-detached-not-restored", error = error.to_string()),
        );
        remove(detached.frame);
        return;
    }
    for panel in detached.frame.dock.panels() {
        crate::workspace::dock::shell::placed(panel, main.key);
    }
    if detached.frame.dock.panels().is_empty() {
        remove(detached.frame);
    }
}

/// Moves panel `id` out of `frame`'s window into a new detached window for the same main window.
pub fn detach(frame: Frame, id: PanelId) {
    if App::get().panels.kind(id) == Some(crate::workspace::dock::panel_kinds::WELCOME) {
        return;
    }
    let workspaces = Workspaces::get();
    let Some(main) = workspaces.workspace_untracked(frame.main) else {
        return;
    };
    frame.dock.take(id);
    let state = DockState::new().with(id, Place::Focused);
    if open(main, state, DEFAULT_SIZE).is_some() {
        crate::workspace::dock::shell::placed(id, main.key);
        activate_moved(id);
    }
    if frame.is_detached() && frame.dock.panels().is_empty() {
        remove(frame);
    }
}

/// Opens panel `id`, which has no place yet, in a new detached window of main window `main` with
/// the size `size`.
pub fn open_panel(main: WindowKey, id: PanelId, size: (f32, f32)) {
    let Some(main) = Workspaces::get().workspace_untracked(main) else {
        return;
    };
    if crate::workspace::dock::layout::requires_open_project(id)
        && App::get().panels.kind(id) != Some(crate::workspace::dock::panel_kinds::PROGRAM)
        && !main.has_views()
    {
        crate::workspace::session::projects::forget(id);
        return;
    }
    if open(main, DockState::new().with(id, Place::Focused), size).is_some() {
        crate::workspace::dock::shell::placed(id, main.key);
    }
}

/// Detaches the focused panel from `frame`'s window.
pub fn detach_focused(frame: Frame) {
    match frame.dock.focused().filter(|p| frame.dock.contains(*p)) {
        Some(panel) => detach(frame, panel),
        None => frame.toast(Tone::Info, tr!("workspace-detach-no-panel")),
    }
}

/// Moves panel `id` from detached window `frame` back to its main window.
///
/// The panel is placed at the spot that [`crate::workspace::dock::shell::place_for`] returns.
pub fn reattach(frame: Frame, id: PanelId) {
    let Some(main) = Workspaces::get().workspace_untracked(frame.main) else {
        return;
    };
    frame.dock.take(id);
    main.dock().insert(
        id,
        crate::workspace::dock::shell::place_for(main.dock(), id),
    );
    crate::workspace::dock::shell::placed(id, main.key);
    activate_moved(id);
    if let Some(handle) = main.frame.handle() {
        handle.focus();
    }
    if frame.dock.panels().is_empty() {
        remove(frame);
    }
}

/// Marks a moved program panel as the active program view.
///
/// Panels of other kinds need nothing.
fn activate_moved(id: PanelId) {
    let app = App::get();
    if app.panels.kind(id) == Some(crate::workspace::dock::panel_kinds::PROGRAM) {
        app.hub.sources.update(|s| s.activate_program(id));
    }
}

/// Time that a tab released outside its window waits for another window to receive the pointer.
///
/// Wayland delivers the events of a drag to the window where it started. The window under the
/// pointer receives the drag only once the pointer enters it. Most compositors report that at once,
/// and some report it only at the next motion.
const LANDING_WAIT: std::time::Duration = std::time::Duration::from_millis(500);

/// Places a tab that was dragged out of `frame` and released outside it.
///
/// If the pointer is over another window of the same main window, the tab joins the tab group under
/// the pointer. If no group is there, it goes to the default place of that window for its kind. If
/// the pointer is over no such window, the tab opens in a new detached window. The function waits
/// up to [`LANDING_WAIT`] for another window to receive the pointer.
pub fn dropped_outside(frame: Frame, id: PanelId, _at: (f32, f32)) {
    if App::get().panels.kind(id) == Some(crate::workspace::dock::panel_kinds::WELCOME) {
        return;
    }
    let workspaces = Workspaces::get();
    let released = std::time::Instant::now();
    // Window of the same main window that received the pointer after the release. Reading it here
    // is tracked, so the wait below wakes when a window receives the pointer.
    let landing = move || {
        let pointer = workspaces
            .pointer
            .get()
            .filter(|p| p.at > released && p.window != frame.own)?;
        let target = workspaces.frame(pointer.window)?;
        (target.main == frame.main).then_some((target, pointer))
    };
    let expired = RwSignal::new_local(false);
    crate::state::tasks::run(async move {
        crate::state::tasks::sleep(LANDING_WAIT).await;
        expired.try_set(true);
    });
    crate::state::tasks::run(async move {
        crate::state::tasks::until(move || expired.get() || landing().is_some()).await;
        expired.dispose();
        let _zone = zgui::reactive::enter_non_reactive_zone();
        if let Some((target, pointer)) = landing() {
            move_into(frame, target, id, pointer.x, pointer.y);
            return;
        }
        if !frame.dock.contains(id) {
            return;
        }
        // A detached window does not give up its only panel, since that would leave it empty.
        if frame.is_detached() && frame.dock.panels().len() <= 1 {
            return;
        }
        detach(frame, id);
    });
}

/// Moves panel `id` from `from` to `target`, dropping it at `(x, y)` in CSS pixels.
fn move_into(from: Frame, target: Frame, id: PanelId, x: f32, y: f32) {
    if !from.dock.contains(id) {
        return;
    }
    from.dock.take(id);
    if !target.dock.receive(id, x, y) {
        target.dock.insert(
            id,
            crate::workspace::dock::shell::place_for(target.dock, id),
        );
    }
    crate::workspace::dock::shell::placed(id, target.main);
    activate_moved(id);
    if let Some(handle) = target.handle() {
        handle.focus();
    }
    if from.is_detached() && from.dock.panels().is_empty() {
        remove(from);
    }
}

/// Moves every detached panel of `main` back into the main window for Reset layout.
pub fn gather(main: Workspace) {
    for detached in Workspaces::get().detached_of(main.key) {
        for panel in detached.frame.dock.panels() {
            detached.frame.dock.take(panel);
            main.dock().insert(
                panel,
                crate::workspace::dock::shell::place_for(main.dock(), panel),
            );
        }
        remove(detached.frame);
    }
}

/// Closes detached window `frame`, matching its close button.
///
/// Each panel closes as if its tab were closed. If the window contains the last open view of a
/// project with unsaved changes, the user is asked first, and choosing Cancel keeps the window
/// open.
pub fn close(frame: Frame) {
    if crate::workspace::session::projects::drafts_block(frame) {
        return;
    }
    let app = App::get();
    let panels = frame.dock.panels();
    // Kirin asks only about a project whose views are all in this window.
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
                    !panels.contains(id) && project.program(&context.program.image).is_some()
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
        tr!("workspace-unsaved-title", project = title.as_str()),
        tr!("workspace-unsaved-last-view"),
        tr!("save"),
        move |decision| match decision {
            Decision::Save => crate::workspace::session::projects::save_project(
                main,
                image.clone(),
                false,
                move |saved| {
                    if saved {
                        close_now(frame);
                    }
                },
            ),
            Decision::Discard => {
                crate::project::knowledge::close(&image);
                close_now(frame);
            }
            Decision::Cancel => {}
        },
    ));
}

fn close_now(frame: Frame) {
    for panel in frame.dock.panels() {
        crate::workspace::session::projects::remove_panel(panel);
    }
    remove(frame);
}

/// Removes detached window `frame` and forgets its panels once they unmount.
pub fn remove(frame: Frame) {
    let workspaces = Workspaces::get();
    // A window that was already removed (e.g. by its last panel leaving) is not removed
    // again.
    if !workspaces
        .detached
        .with_untracked(|d| d.iter().any(|d| d.frame.own == frame.own))
    {
        return;
    }
    // The panels leave the dock first so that no view reads a model that is being disposed.
    let panels = frame.dock.panels();
    for panel in &panels {
        frame.dock.remove(*panel);
    }
    crate::workspace::session::projects::after_unmount(panels.clone(), move || {
        for panel in panels {
            crate::workspace::session::projects::forget(panel);
        }
    });
    workspaces
        .detached
        .update(|d| d.retain(|d| d.frame.own != frame.own));
    workspaces.close_and_dispose(frame.own, frame.handle());
}

/// Renders the root of a detached window with its frame, its dock, and overlays above the dock.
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
    // The title matches the title of the main window.
    let title_effect = {
        let window = window.clone();
        RenderEffect::new(move |_| {
            let title = Workspaces::get().workspace(frame.main).map_or_else(
                || "Kirin".to_owned(),
                crate::workspace::dock::tabs::window_title,
            );
            window.set_title(title);
        })
    };
    on_cleanup_local(move || drop(title_effect));
    let root = NodeRef::new();
    let workspaces = Workspaces::get();
    let keys = crate::workspace::commands::keys::handler(frame, root);
    let focus_kept = crate::workspace::commands::keys::keep_focus(root);
    on_cleanup_local(move || drop(focus_kept));
    view! {
        NotificationToaster(window = frame.window_id(), has_statusbar = false)
        ModalHost()
        PopoverHost()
        WindowFrame {
            column(
                class = "kirin-window__body",
                node_ref = root,
                tabindex = Focus::Programmatic,
                on:key_down = keys,
                on:pointer_enter = move |ev| workspaces.heard_pointer(frame.own, ev.position.x.0, ev.position.y.0),
                on:pointer_move = move |ev| workspaces.heard_pointer(frame.own, ev.position.x.0, ev.position.y.0)
            ) {
                box(class = "kirin-content") {
                    DockView(frame = frame)
                }
                Palette(frame = frame)
            }
        }
    }
}
