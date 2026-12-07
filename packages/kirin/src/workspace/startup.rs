//! Starts Kirin. It parses the command line, restores the windows of the saved session, and opens
//! main windows.

use crate::theme::ThemeRootProps;
use std::ffi::OsString;
use std::path::PathBuf;

use crate::state::App;
use kirin_dock::{Dock, DockState};
use zgui::prelude::*;
use zgui::reactive::RenderEffect;

use crate::workspace::frame::{Workspace, WorkspaceRootProps};
use crate::workspace::session::{self, Layout, SessionFile, WindowState};
use crate::workspace::workspaces::Workspaces;

/// The requests made on the command line.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Arguments {
    /// A file to import in the first window.
    pub import: Option<PathBuf>,
    /// `--import-raw`: import it through the raw-import wizard.
    pub raw: bool,
    /// `--sample`: open the built-in sample program in the first window.
    pub sample: bool,
}

impl Arguments {
    pub fn parse(arguments: impl Iterator<Item = OsString>) -> Self {
        let mut parsed = Self::default();
        for argument in arguments {
            if argument == "--import-raw" {
                parsed.raw = true;
            } else if argument == "--sample" {
                parsed.sample = true;
            } else if !argument.to_string_lossy().starts_with('-') && parsed.import.is_none() {
                parsed.import = Some(PathBuf::from(argument));
            }
        }
        parsed
    }
}

/// Size of a new main window in CSS pixels.
const DEFAULT_SIZE: (f32, f32) = (1200.0, 800.0);
/// Smallest size of a main window in CSS pixels. The user chose this size.
pub const MIN_SIZE: (f32, f32) = (400.0, 320.0);

/// Opens every window of the saved session, or one with the default layout.
///
/// The first window takes the command line. Saving the session starts as it changes.
pub fn start(app: App, arguments: Arguments) {
    // Runs once: what it reads decides what opens, and nothing reruns it. The windows' views are
    // built later, when each window opens.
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
        first.warn("layout", title, message);
    }
    for problem in app.startup_problems.get_value() {
        first.warn("keys", "Shortcuts not loaded", problem);
    }
    if arguments.sample && !first.has_views() {
        crate::workspace::views::open_sample(first);
    }
    if let Some(path) = arguments.import {
        crate::workspace::import::begin(first, path, arguments.raw);
    }
    crate::forms::import::recovery::check(app, first.frame.window_id());
    // Saved shortly after anything in it changes.
    let effect = RenderEffect::new(move |_| {
        let session = snapshot();
        workspaces.session.changed(session, |error| {
            if let Some(workspace) = Workspaces::get().all().into_iter().next() {
                workspace.warn("layout-save", "Layout not saved", error);
            }
        });
    });
    std::mem::forget(effect);
}

/// Returns the current session.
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
                layout: Layout::of(workspace.dock()),
                detached: workspaces
                    .detached_of(workspace.key)
                    .into_iter()
                    .map(|d| d.state())
                    .collect(),
            }
        })
        .collect();
    SessionFile {
        version: session::VERSION,
        windows,
    }
}

/// Opens a main window with the size and layout of `state`, or the defaults if it has no state.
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
    let (layout, detached) = match state {
        Some(state) => (Some(state.layout), state.detached),
        None => (None, Vec::new()),
    };
    let restored = match layout {
        Some(layout) => match layout.restore_into(workspace.dock()) {
            Ok(()) => true,
            Err(error) => {
                // The saved file is kept as it is.
                workspaces.session.set_writable(false);
                workspace.warn(
                    "layout",
                    "Layout not restored",
                    format!("{error}. The default layout is shown."),
                );
                false
            }
        },
        None => false,
    };
    if restored {
        for panel in workspace.dock().panels() {
            crate::workspace::shell::placed(panel, key);
        }
    } else {
        crate::workspace::layout::default_layout(workspace);
    }
    if let Some(windows) = App::get().dialogs.registry() {
        let options = crate::widgets::window::options("Kirin")
            .with_application_id("kirin")
            .with_size(size.0, size.1)
            .with_min_size(MIN_SIZE.0, MIN_SIZE.1);
        let handle = windows.open(
            options,
            move || view! { ThemeRoot { WorkspaceRoot(workspace = workspace) } },
        );
        workspace.frame.handle.set_value(Some(handle));
    }
    // After the main window's own layout, whose program views install the projects the detached
    // ones show.
    for state in detached {
        crate::workspace::detached::restore(workspace, state);
    }
    if workspaces.focused.get_untracked().is_none() {
        workspaces.focused.set(Some(key));
    }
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
