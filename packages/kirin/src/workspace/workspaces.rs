//! Tracks the main windows, the saved session, and the recent files.
//!
//! Each main window holds at most one project, like a VS Code window holds a folder.
//! Importing into a window that already has a project adds to it or opens another window.
//! The session, which holds the layout of every window, and the recent files belong to the
//! application and are shared by all windows.

use super::Workspace;
use gpui_kit::{
    component::{TitleBar, dock::DockAreaState},
    *,
};
use kirin_app::{recent::RecentFiles, session::Writer};
use serde::{Deserialize, Serialize};
use std::{path::PathBuf, sync::Arc};

/// Returns the window id under which the program views of `window` are registered.
///
/// See `navigation::Sources`. For a detached window (`detached.rs`), returns the id of its
/// main window, because its panels belong to the project of that window.
pub fn id(window: &Window) -> u64 {
    let own = own_id(window);
    OWNERS.with_borrow(|owners| owners.get(&own).copied().unwrap_or(own))
}

/// Returns the own id of `window`, even when it is a detached window.
pub fn own_id(window: &Window) -> u64 {
    window.window_handle().window_id().as_u64()
}

thread_local! {
    /// Main window id for each detached window id.
    static OWNERS: std::cell::RefCell<std::collections::HashMap<u64, u64>> =
        Default::default();
}

/// Records `detached` as a window of `owner`, or forgets it when `owner` is `None`.
///
/// See `id`.
pub(crate) fn set_owner(detached: u64, owner: Option<u64>) {
    OWNERS.with_borrow_mut(|owners| match owner {
        Some(owner) => owners.insert(detached, owner),
        None => owners.remove(&detached),
    });
}

/// Saved session holding every main window, in the order they were opened.
#[derive(Serialize, Deserialize)]
struct SessionFile {
    version: u32,
    windows: Vec<WindowState>,
}
const SESSION_VERSION: u32 = 2;

/// Saved state of a main window in the session.
#[derive(Clone, Serialize, Deserialize)]
pub struct WindowState {
    pub width: f32,
    pub height: f32,
    pub dock: DockAreaState,

    /// Detached windows that belong to this main window, see `detached.rs`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub detached: Vec<DetachedState>,
}

/// Saved state of a detached window in the session.
#[derive(Clone, Serialize, Deserialize)]
pub struct DetachedState {
    pub width: f32,
    pub height: f32,
    pub dock: DockAreaState,
}

/// Application-wide window list, session writer, and recent files.
struct App_ {
    /// Every main window and its workspace, in the order they were opened.
    windows: Vec<(AnyWindowHandle, WeakEntity<Workspace>)>,
    session: Arc<Writer>,

    /// If false, the saved session could not be read and is kept unchanged on disk.
    session_writable: bool,
    pending_save: Option<Task<()>>,
    recent: Entity<Recent>,
}
impl Global for App_ {}

/// Recently opened projects, shown on the welcome screen of every window.
pub struct Recent {
    pub files: RecentFiles,
    writer: Arc<Writer>,
    writable: bool,
}

/// Contents of the saved session, read before any window opens.
pub struct Startup {
    pub windows: Vec<WindowState>,

    /// Problem to show in the first window, as a title and a message.
    pub warning: Option<(&'static str, String)>,
}

fn state_path() -> PathBuf {
    kirin_app::paths::state()
        .unwrap_or_else(|| std::env::temp_dir().join("kirin"))
        .join("workspace.json")
}

/// Reads the session and recent files and sets up their writers.
pub fn init(cx: &mut App) -> Startup {
    let session_path = state_path();
    let recent_path = session_path.with_file_name("recent-files.json");
    let recent_missing = !recent_path.exists();
    let recent = RecentFiles::load(&recent_path);
    let recent_writable = recent.is_ok();
    let mut files = recent.unwrap_or_default();
    let mut startup = Startup {
        windows: Vec::new(),
        warning: None,
    };
    let mut writable = true;

    match std::fs::read(&session_path) {
        Ok(bytes) => match serde_json::from_slice::<serde_json::Value>(&bytes) {
            Ok(value) if value["version"] == SESSION_VERSION => {
                if let Err(error) = reserve_panel_ids(&value) {
                    writable = false;
                    startup.warning = Some((
                        "Layout not restored",
                        format!("{error}. The saved file is kept."),
                    ));
                } else {
                    match serde_json::from_value::<SessionFile>(value.clone()) {
                        Ok(session) => startup.windows = session.windows,
                        Err(_) => {
                            writable = false;
                            startup.warning = Some((
                                "Layout not restored",
                                "The saved layout is damaged. It is kept unchanged.".into(),
                            ));
                        }
                    }
                }
                if recent_missing {
                    for path in session_sources(&value).into_iter().rev() {
                        files.opened(path);
                    }
                }
            }

            // A session file with another version is not read. The default layout replaces
            // it on the next save.
            Ok(value) if value["version"].is_u64() => {
                startup.warning = Some((
                    "Layout reset",
                    "The saved layout was from an older version of Kirin, so the default \
                     layout is shown."
                        .into(),
                ));
            }
            _ => {
                writable = false;
                startup.warning = Some((
                    "Layout not restored",
                    "The saved layout is damaged. It is kept unchanged.".into(),
                ));
            }
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            writable = false;
            startup.warning = Some((
                "Layout not restored",
                format!("{error}. The saved file is kept."),
            ));
        }
    }
    let recent = cx.new(|_| Recent {
        files,
        writer: Arc::new(Writer::new(recent_path)),
        writable: recent_writable,
    });
    cx.set_global(App_ {
        windows: Vec::new(),
        session: Arc::new(Writer::new(session_path)),
        session_writable: writable,
        pending_save: None,
        recent,
    });

    if recent_missing {
        persist_recent(cx);
    }

    // Writes the layout of every window once more when the application quits.
    cx.on_app_quit(|cx| {
        let analysis = crate::panels::program::decode::shutdown(cx);
        let session = session_write(cx);
        let recent = recent_write(cx);
        async move {
            analysis.await;

            if let Some(work) = recent
                && let Err(error) = work.await
            {
                log::warn!(target: "kirin::ui", "Could not save recent files on exit: {error}");
            }
            if let Some(work) = session
                && let Err(error) = work.await
            {
                log::warn!(target: "kirin::ui", "Could not save layout on exit: {error}");
            }
        }
    })
    .detach();
    startup
}

/// Opens a main window with the layout in `state`, or the default layout.
///
/// If `first`, this is the window Kirin starts with, and it imports the file named on the
/// command line.
pub fn open(state: Option<WindowState>, first: bool, cx: &mut App) -> Option<AnyWindowHandle> {
    let (width, height) = state
        .as_ref()
        .map_or((1200., 800.), |state| (state.width, state.height));
    let (layout, detached) = state.map_or((None, Vec::new()), |state| {
        (Some(state.dock), state.detached)
    });
    let handle = gpui_kit::open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(width.max(400.)), px(height.max(320.))),
                cx,
            ))),
            window_min_size: Some(size(px(400.), px(320.))),
            window_decorations: Some(WindowDecorations::Client),
            window_background: WindowBackgroundAppearance::Transparent,
            ..TitleBar::window_options()
        },
        cx,
        move |window, cx| cx.new(|cx| Workspace::new(window, layout, first, cx)),
    );

    match handle {
        Ok((handle, workspace)) => {
            // Detached windows open after the layout of the main window, because its program
            // views install the projects that the detached windows show.
            if !detached.is_empty() {
                let workspace = workspace.downgrade();
                cx.defer(move |cx| {
                    for state in detached {
                        super::detached::open(
                            handle,
                            workspace.clone(),
                            Some(state),
                            Vec::new(),
                            cx,
                        );
                    }
                });
            }
            Some(handle)
        }
        Err(error) => {
            log::warn!(target: "kirin::ui", "Could not open a Kirin window: {error}");
            None
        }
    }
}

/// Opens a window with the default layout and runs `then` on its workspace
/// once it is set up.
pub fn open_then(
    cx: &mut App,
    then: impl FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>) + 'static,
) {
    let Some(handle) = open(None, false, cx) else {
        return;
    };
    let Some(workspace) = workspace_of(handle, cx) else {
        return;
    };
    let _ = handle.update(cx, |_, window, cx| {
        workspace.update(cx, |_, cx| cx.defer_in(window, then));
        window.activate_window();
    });
}

/// Records the workspace of a new main window.
pub(crate) fn register(window: &Window, workspace: WeakEntity<Workspace>, cx: &mut App) {
    cx.global_mut::<App_>()
        .windows
        .push((window.window_handle(), workspace));
}

/// Returns every open main window and its workspace, in the order they were opened.
pub fn all(cx: &App) -> Vec<(AnyWindowHandle, Entity<Workspace>)> {
    let open = cx.windows();
    cx.try_global::<App_>()
        .map(|app| {
            app.windows
                .iter()
                .filter(|(handle, _)| open.contains(handle))
                .filter_map(|(handle, workspace)| Some((*handle, workspace.upgrade()?)))
                .collect()
        })
        .unwrap_or_default()
}

/// Runs an application command where no workspace listens, such as in Preferences.
///
/// The command (see `command_actions::APPLICATION`) runs in the frontmost main window, or
/// otherwise in the first window opened.
pub fn run_app_command(id: &'static str, cx: &mut App) {
    let windows = all(cx);
    let frontmost = cx.window_stack().and_then(|stack| {
        stack.into_iter().find_map(|handle| {
            windows
                .iter()
                .find(|(window, _)| *window == handle)
                .cloned()
        })
    });
    let Some((handle, workspace)) = frontmost.or_else(|| windows.first().cloned()) else {
        return;
    };
    let _ = handle.update(cx, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.execute_command(id, window, cx)
        })
    });
}

fn workspace_of(handle: AnyWindowHandle, cx: &App) -> Option<Entity<Workspace>> {
    all(cx)
        .into_iter()
        .find(|(window, _)| *window == handle)
        .map(|(_, workspace)| workspace)
}

/// Returns the main window with id `window` and its workspace, see `id`.
pub fn by_id(window: u64, cx: &App) -> Option<(AnyWindowHandle, Entity<Workspace>)> {
    all(cx)
        .into_iter()
        .find(|(handle, _)| handle.window_id().as_u64() == window)
}

/// Forgets the workspace of a closed window.
pub(crate) fn unregister(handle: AnyWindowHandle, cx: &mut App) {
    if cx.has_global::<App_>() {
        cx.global_mut::<App_>()
            .windows
            .retain(|(window, workspace)| *window != handle && workspace.upgrade().is_some());
    }
}

/// Returns the current session, with the layout of every window.
fn snapshot(cx: &App) -> SessionFile {
    let windows = all(cx)
        .into_iter()
        .map(|(_, workspace)| {
            let workspace = workspace.read(cx);
            let (width, height) = workspace.window_size;
            WindowState {
                width,
                height,
                dock: workspace.dock.read(cx).dump(cx),
                detached: super::detached::snapshot(workspace.window_id, cx),
            }
        })
        .collect();
    SessionFile {
        version: SESSION_VERSION,
        windows,
    }
}

fn session_write(cx: &mut App) -> Option<Task<std::io::Result<bool>>> {
    let app = cx.try_global::<App_>()?;
    if !app.session_writable {
        return None;
    }
    let writer = app.session.clone();
    let generation = writer.request();
    let state = snapshot(cx);
    Some(
        cx.background_executor()
            .spawn(async move { writer.write(generation, &state) }),
    )
}

/// Saves the layout of every window after 200 ms without further changes.
pub fn save_session(cx: &mut App) {
    let Some(app) = cx.try_global::<App_>() else {
        return;
    };

    if !app.session_writable {
        return;
    }
    let timer = cx
        .background_executor()
        .timer(std::time::Duration::from_millis(200));
    let task = cx.spawn(async move |cx| {
        timer.await;
        let Some(work) = cx.update(session_write) else {
            return;
        };

        if let Err(error) = work.await {
            cx.update(|cx| {
                if let Some((_, workspace)) = all(cx).into_iter().next() {
                    workspace.update(cx, |workspace, cx| {
                        workspace.warn("layout-save", "Layout not saved", error.to_string());
                        cx.notify();
                    });
                }
            });
        }
    });
    cx.global_mut::<App_>().pending_save = Some(task);
}

/// Returns the recent files, which the welcome screen of every window observes.
pub fn recent(cx: &App) -> Entity<Recent> {
    cx.global::<App_>().recent.clone()
}

fn recent_write(cx: &mut App) -> Option<Task<std::io::Result<bool>>> {
    let recent = recent(cx).read(cx);
    if !recent.writable {
        return None;
    }
    let writer = recent.writer.clone();
    let generation = writer.request();
    let files = recent.files.clone();
    Some(
        cx.background_executor()
            .spawn(async move { writer.write(generation, &files) }),
    )
}

/// Changes the recent files and saves them.
pub fn update_recent(cx: &mut App, change: impl FnOnce(&mut RecentFiles)) {
    recent(cx).update(cx, |recent, cx| {
        change(&mut recent.files);
        cx.notify();
    });
    persist_recent(cx);
}

fn persist_recent(cx: &mut App) {
    let Some(work) = recent_write(cx) else {
        return;
    };
    cx.spawn(async move |cx| {
        if let Err(error) = work.await {
            cx.update(|cx| {
                for (_, workspace) in all(cx) {
                    workspace.update(cx, |workspace, cx| {
                        workspace.warn("recent", "Recent files not saved", error.to_string());
                        cx.notify();
                    });
                }
            });
        }
    })
    .detach();
}

impl Workspace {
    /// Returns `true` if this window shows any program view.
    pub(super) fn has_views(&self, cx: &App) -> bool {
        let hub = crate::panel_hub::hub(cx).read(cx);
        hub.sources
            .programs
            .iter()
            .any(|(id, window)| *window == self.window_id && hub.views.contains_key(id))
    }
}

/// Reserves the ids of saved Kirin panels so new panels cannot reuse them.
///
/// # Errors
///
/// Returns an error if a Kirin panel has an invalid id or two panels share an id.
fn reserve_panel_ids(value: &serde_json::Value) -> Result<(), &'static str> {
    fn visit(
        value: &serde_json::Value,
        ids: &mut std::collections::BTreeSet<u64>,
    ) -> Result<(), &'static str> {
        match value {
            serde_json::Value::Object(object) => {
                if object
                    .get("panel_name")
                    .and_then(|v| v.as_str())
                    .is_some_and(|name| name.starts_with("kirin."))
                    && let Some(saved) = value
                        .get("info")
                        .and_then(|v| v.get("panel"))
                        .and_then(|v| v.get("id"))
                {
                    let id = saved
                        .as_u64()
                        .filter(|id| *id != 0)
                        .ok_or("Invalid panel identity")?;
                    if !ids.insert(id) {
                        return Err("Duplicate panel identities");
                    }
                }
                for child in object.values() {
                    visit(child, ids)?;
                }
            }
            serde_json::Value::Array(array) => {
                for child in array {
                    visit(child, ids)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
    let mut ids = std::collections::BTreeSet::new();
    visit(value, &mut ids)?;

    for id in ids {
        kirin_app::identity::reserve(id);
    }
    Ok(())
}

/// Returns the distinct project paths of the program views in a saved session.
fn session_sources(value: &serde_json::Value) -> Vec<PathBuf> {
    fn collect(value: &serde_json::Value, paths: &mut Vec<PathBuf>) {
        if value["panel_name"] == "kirin.program"
            && let Some(source) = value["info"]["panel"]["project"].as_str()
            && !source.is_empty()
        {
            let path = PathBuf::from(source);
            if !paths.contains(&path) {
                paths.push(path);
            }
        }
        match value {
            serde_json::Value::Object(object) => {
                for value in object.values() {
                    collect(value, paths);
                }
            }
            serde_json::Value::Array(array) => {
                for value in array {
                    collect(value, paths);
                }
            }
            _ => {}
        }
    }
    let mut paths = Vec::new();
    collect(value, &mut paths);
    paths
}

#[cfg(test)]
mod session_tests {
    #[test]
    fn recent_sources_only_come_from_program_panels_and_are_deduplicated() {
        let panel = serde_json::json!({"panel_name":"kirin.program","info":{"panel":{"project":"/binary/one"}}});
        let layout = serde_json::json!({"children":[panel.clone(), panel,
            {"panel_name":"kirin.companion","info":{"panel":{"project":"/ignore"}}},
            {"panel_name":"kirin.program","info":{"panel":{"project":null}}}]});
        assert_eq!(
            super::session_sources(&layout),
            [std::path::PathBuf::from("/binary/one")]
        );
    }

    #[test]
    fn duplicate_panel_identities_are_rejected_before_restore() {
        let panel = serde_json::json!({"panel_name":"kirin.program","info":{"panel":{"id":17}}});
        assert!(super::reserve_panel_ids(&serde_json::json!([panel.clone(), panel])).is_err());
        assert!(
            super::reserve_panel_ids(
                &serde_json::json!({"panel_name":"kirin.program","info":{"panel":{}}})
            )
            .is_ok()
        );
    }
}
