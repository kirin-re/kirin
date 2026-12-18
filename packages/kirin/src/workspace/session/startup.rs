//! Command-line parsing, session restore, and the first main windows at startup.

use crate::theme::ThemeRootProps;
use std::ffi::OsString;
use std::path::PathBuf;

use crate::state::App;
use zdock::{Dock, DockState};
use zgui::prelude::*;
use zgui::reactive::RenderEffect;

use crate::workspace::dock::workspaces::Workspaces;
use crate::workspace::frame::{Workspace, WorkspaceRootProps};
use crate::workspace::session::{self, SessionFile, WindowState};

/// Options given on the command line.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Arguments {
    /// File to import in the first window.
    pub import: Option<PathBuf>,
    /// If true, `--import-raw` was given, so the file is imported through the raw-import wizard.
    pub raw: bool,
}

impl Arguments {
    /// Parses the arguments that follow the program name.
    ///
    /// The first plain argument is the file to import. Other options are ignored.
    pub fn parse(arguments: impl Iterator<Item = OsString>) -> Self {
        let mut parsed = Self::default();
        for argument in arguments {
            if argument == "--import-raw" {
                parsed.raw = true;
            } else if !argument.to_string_lossy().starts_with('-') && parsed.import.is_none() {
                parsed.import = Some(PathBuf::from(argument));
            }
        }
        parsed
    }
}

/// Size of a new main window in CSS pixels.
const DEFAULT_SIZE: (f32, f32) = (1200.0, 800.0);
/// Smallest size of a main window in CSS pixels. The content of a main window must remain usable at
/// this size.
pub const MIN_SIZE: (f32, f32) = (400.0, 320.0);

/// Opens every window of the saved session, or one window with the default layout.
///
/// If the command line contains a file, the first window opens it. Kirin then saves the session
/// after each change to the layout.
pub fn start(arguments: Arguments) {
    let app = App::get();
    // Reads here are not tracked, because this runs once and nothing runs it again. The views of
    // each window are built later, when the window opens.
    let _zone = zgui::reactive::enter_non_reactive_zone();
    let workspaces = Workspaces::get();
    let startup = session::read();
    workspaces.session.set_writable(startup.writable);
    workspaces.recent.seed(startup.sources);
    let mut windows = startup.windows.into_iter();
    let first = open_window(windows.next());
    for state in windows {
        open_window(Some(state));
    }
    if let Some((title, message)) = startup.warning {
        first.warn("layout", &title, message);
    }
    for problem in app.startup_problems.get_value() {
        first.warn("keys", &tr!("workspace-shortcuts-not-loaded"), problem);
    }
    if let Some(path) = arguments.import {
        crate::workspace::session::import::begin(first, path, arguments.raw);
    }
    crate::forms::recovery::check(first.frame.window_id());
    // This runs on each change. The session writer then saves after a short delay.
    let effect = RenderEffect::new(move |_| {
        let session = snapshot();
        workspaces.session.changed(session, |error| {
            if let Some(workspace) = Workspaces::get().all().into_iter().next() {
                workspace.warn("layout-save", &tr!("workspace-layout-not-saved"), error);
            }
        });
    });
    std::mem::forget(effect);
}

/// Returns the current session with every main window and its detached windows.
pub fn snapshot() -> SessionFile {
    let workspaces = Workspaces::get();
    workspaces.track();
    let windows = workspaces
        .main
        .get()
        .into_iter()
        .map(|workspace| {
            let (width, height) = workspace.frame.size.get();
            WindowState {
                width,
                height,
                layout: crate::workspace::session::Layout::of(workspace.dock()),
                detached: workspaces
                    .detached_of(workspace.key)
                    .into_iter()
                    .map(|d| d.state())
                    .collect(),
                project_layout: workspace.project_layout.get(),
                welcome_layout: workspace.welcome_layout.get(),
            }
        })
        .collect();
    SessionFile {
        version: session::VERSION,
        windows,
    }
}

/// Opens a main window with the size and layout of `state`, or with the defaults if there is no
/// state.
pub fn open_window(state: Option<WindowState>) -> Workspace {
    let workspaces = Workspaces::get();
    let key = workspaces.mint();
    let (width, height) = state
        .as_ref()
        .map_or(DEFAULT_SIZE, |state| (state.width, state.height));
    let size = (width.max(MIN_SIZE.0), height.max(MIN_SIZE.1));
    let workspace = workspaces.own(key, || {
        Workspace::new(key, Dock::new(DockState::new()), size)
    });
    workspaces.main.update(|m| m.push(workspace));
    let (layout, detached, project_layout, welcome_layout) = match state {
        Some(state) => (
            Some(state.layout),
            state.detached,
            state.project_layout,
            state.welcome_layout,
        ),
        None => (None, Vec::new(), None, None),
    };
    if let Some(stashed) = project_layout {
        workspace.project_layout.set(Some(stashed));
    }
    if let Some(stashed) = welcome_layout {
        workspace.welcome_layout.set(Some(stashed));
    }
    let restored = match layout {
        Some(layout) => {
            // Preserve the program slot when restoring a session whose program view was not saved
            // (for example, an untitled project).
            let stashed_from_unsaved = (layout.program_slot.is_some()
                && layout
                    .panels
                    .iter()
                    .all(|r| r.kind != crate::workspace::dock::panel_kinds::PROGRAM))
            .then(|| layout.clone());
            match layout.restore_into(workspace.dock()) {
                Ok(()) => {
                    if let Some(stashed) = stashed_from_unsaved
                        && !workspace.has_views()
                    {
                        workspace.project_layout.set(Some(stashed));
                    }
                    true
                }
                Err(error) => {
                    // Saving stops so that the damaged session file is kept as it is.
                    workspaces.session.set_writable(false);
                    workspace.warn(
                        "layout",
                        &tr!("workspace-layout-not-restored"),
                        tr!("workspace-layout-default-shown", error = error.to_string()),
                    );
                    false
                }
            }
        }
        None => false,
    };
    if restored {
        for panel in workspace.dock().panels() {
            crate::workspace::dock::shell::placed(panel, key);
        }
    } else {
        crate::workspace::dock::layout::default_layout(workspace);
    }
    if let Some(windows) = App::get().dialogs.registry() {
        let options = crate::widgets::window::options("Kirin")
            .with_size(size.0, size.1)
            .with_min_size(MIN_SIZE.0, MIN_SIZE.1);
        let handle = windows.open(
            options,
            move || view! { ThemeRoot { WorkspaceRoot(workspace = workspace) } },
        );
        workspace.frame.handle.set_value(Some(handle));
    }
    // The detached windows are restored after the layout of the main window, because its program
    // views install the projects that the detached windows show.
    for state in detached {
        crate::workspace::dock::detached::restore(workspace, state);
    }
    if restored {
        crate::workspace::dock::layout::reconcile_startup(workspace);
    }
    if workspaces.focused.get_untracked().is_none() {
        workspaces.focused.set(Some(key));
    }
    crate::extensions::on_workspace_opened(workspace);
    workspace
}

/// Opens a window with the default layout and runs `then` on it.
pub fn open_window_then(then: impl FnOnce(Workspace) + 'static) {
    let workspace = open_window(None);
    then(workspace);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(arguments: &[&str]) -> Arguments {
        Arguments::parse(arguments.iter().map(OsString::from))
    }

    #[test]
    fn the_first_plain_argument_is_imported() {
        assert_eq!(parse(&[]), Arguments::default());
        let parsed = parse(&["--import-raw", "/bin/a", "/bin/b"]);
        assert_eq!(parsed.import, Some(PathBuf::from("/bin/a")));
        assert!(parsed.raw);
        assert!(!parse(&["/bin/a"]).raw);
    }
}
