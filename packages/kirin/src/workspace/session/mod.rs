//! Saving and restoring the session.
//!
//! Kirin saves the size and layout of every main window and of its detached windows to
//! `workspace.json` in the state directory. It saves shortly after a change, and once more when
//! Kirin quits.
//!
//! A layout contains the arrangement of the dock, which lists panels by ID only, plus the kind
//! and saved state of each panel. Each panel kind restores its own panels from that state.

pub mod file_drop;
pub mod import;
pub mod projects;
pub mod recent;
pub mod startup;

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;

use crate::state::App;
use kirin_app::session::Writer;
use serde::{Deserialize, Serialize};
use zdock::{Dock, DockState};
use zgui::prelude::*;

/// Time to wait after a session change before saving so that a burst of changes saves once.
const SAVE_DELAY: std::time::Duration = std::time::Duration::from_secs(1);

/// Format version that this build writes. A file of another version is replaced by the default
/// layout.
pub const VERSION: u32 = 3;

/// Session file as it is written to disk.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionFile {
    pub version: u32,
    pub windows: Vec<WindowState>,
}

/// Main window of the session.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct WindowState {
    pub width: f32,
    pub height: f32,
    pub layout: Layout,
    /// Detached windows of the main window.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub detached: Vec<DetachedState>,
    /// Project layout saved while no project is open.
    #[serde(
        default,
        alias = "program_layout",
        skip_serializing_if = "Option::is_none"
    )]
    pub project_layout: Option<Layout>,
    /// Welcome layout saved while a project is open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub welcome_layout: Option<Layout>,
}

/// Detached window of the session.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct DetachedState {
    pub width: f32,
    pub height: f32,
    pub layout: Layout,
}

/// Saved arrangement of a dock with a record for each panel in it.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Layout {
    pub dock: DockState,
    pub panels: Vec<PanelRecord>,
    /// Panel ID of a program view in `dock`, kept so that project layout restore can place the
    /// next program view in the same tab group even when the view's own state is not saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub program_slot: Option<u64>,
}

/// Saved form of a panel. The panel kind restores the panel from it.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct PanelRecord {
    pub id: u64,
    pub kind: String,
    #[serde(default)]
    pub state: serde_json::Value,
}

impl Layout {
    /// Returns the current layout of `dock`.
    ///
    /// Reads the saved state of every panel, so a change to the state of any panel changes the
    /// layout.
    pub fn of(dock: Dock) -> Self {
        let app = App::get();
        let dock_panels = dock.panels();
        let program_slot = dock_panels
            .iter()
            .copied()
            .find(|id| app.panels.kind(*id) == Some(crate::workspace::dock::panel_kinds::PROGRAM));
        let panels = dock_panels
            .into_iter()
            .filter_map(|id| {
                let (kind, state) = crate::workspace::dock::panel_kinds::save(id)?;
                Some(PanelRecord { id, kind, state })
            })
            .collect();
        Self {
            dock: dock.save(),
            panels,
            program_slot,
        }
    }

    /// Creates the model of every panel and shows the arrangement in `dock`.
    ///
    /// Panels that could not be created at all are left out.
    pub fn restore_into(self, dock: Dock) -> Result<(), String> {
        // The arrangement is checked before any panel is created so that a rejected layout creates
        // no panels.
        self.dock.validate()?;
        let app = App::get();
        let mut restored = BTreeSet::new();
        for record in self.panels {
            let id = record.id;
            crate::workspace::dock::panel_kinds::restore(record);
            if app.panels.kind(id).is_some() {
                restored.insert(id);
            }
        }
        dock.load(self.dock)?;
        for panel in dock.panels() {
            if !restored.contains(&panel) {
                dock.remove(panel);
            }
        }
        Ok(())
    }
}

/// Returns the path of the session file.
pub fn path() -> PathBuf {
    kirin_app::paths::state()
        .unwrap_or_else(|| std::env::temp_dir().join("kirin"))
        .join("workspace.json")
}

/// Saved session, read before any window opens.
pub struct Startup {
    pub windows: Vec<WindowState>,
    /// Problem to show in the first window.
    pub warning: Option<(String, String)>,
    /// Controls whether the file may be written. A damaged file is kept unchanged.
    pub writable: bool,
    /// Project files that the program views of the session had open. The recent files list uses
    /// them.
    pub sources: Vec<PathBuf>,
}

/// Reads the session file and returns the windows to restore with any problem to show.
pub fn read() -> Startup {
    let mut startup = Startup {
        windows: Vec::new(),
        warning: None,
        writable: true,
        sources: Vec::new(),
    };
    let damaged = |startup: &mut Startup, message: String| {
        startup.writable = false;
        startup.warning = Some((tr!("workspace-layout-not-restored"), message));
    };
    match std::fs::read(path()) {
        Ok(bytes) => match serde_json::from_slice::<serde_json::Value>(&bytes) {
            Ok(value) if value["version"] == VERSION => {
                match serde_json::from_value::<SessionFile>(value) {
                    Ok(session) => match session.reserve() {
                        Ok(()) => {
                            startup.sources = session.sources();
                            startup.windows = session.windows;
                        }
                        Err(error) => damaged(
                            &mut startup,
                            tr!("workspace-layout-file-kept", error = error.to_string()),
                        ),
                    },
                    Err(_) => damaged(&mut startup, tr!("workspace-layout-damaged")),
                }
            }
            // A layout from an older version is replaced by the default layout instead of being
            // converted.
            Ok(value) if value["version"].is_u64() => {
                startup.warning = Some((
                    tr!("workspace-layout-reset"),
                    tr!("workspace-layout-from-older-version"),
                ));
            }
            _ => damaged(&mut startup, tr!("workspace-layout-damaged")),
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => damaged(
            &mut startup,
            tr!("workspace-layout-file-kept", error = error.to_string()),
        ),
    }
    startup
}

impl SessionFile {
    fn records(&self) -> impl Iterator<Item = &PanelRecord> {
        self.windows.iter().flat_map(|w| {
            w.layout
                .panels
                .iter()
                .chain(w.detached.iter().flat_map(|d| d.layout.panels.iter()))
        })
    }

    /// Reserves every panel ID in the saved session so that new panels never reuse one.
    ///
    /// # Errors
    ///
    /// Returns an error if the session contains the same panel twice.
    fn reserve(&self) -> Result<(), &'static str> {
        let ids = ids(self.records().map(|r| r.id))?;
        for id in ids {
            kirin_app::identity::reserve(id);
        }
        for window in &self.windows {
            for layout in window
                .project_layout
                .iter()
                .chain(window.welcome_layout.iter())
            {
                for record in &layout.panels {
                    if record.id != 0 {
                        kirin_app::identity::reserve(record.id);
                    }
                }
            }
        }
        Ok(())
    }

    /// Returns the project files that program views had open.
    ///
    /// Each file appears once, in the order it was first seen.
    fn sources(&self) -> Vec<PathBuf> {
        let mut paths = Vec::new();
        for record in self.records() {
            if record.kind == crate::workspace::dock::panel_kinds::PROGRAM
                && let Some(project) = record.state["project"].as_str()
                && !project.is_empty()
            {
                let path = PathBuf::from(project);
                if !paths.contains(&path) {
                    paths.push(path);
                }
            }
        }
        paths
    }
}

fn ids(saved: impl Iterator<Item = u64>) -> Result<BTreeSet<u64>, &'static str> {
    let mut ids = BTreeSet::new();
    for id in saved {
        if id == 0 {
            return Err("Invalid panel identity");
        }
        if !ids.insert(id) {
            return Err("Duplicate panel identities");
        }
    }
    Ok(ids)
}

/// Writes the session shortly after it changes.
#[derive(Copy, Clone)]
pub struct Saver {
    writer: StoredValue<Arc<Writer>, LocalStorage>,
    writable: StoredValue<bool, LocalStorage>,
    last: StoredValue<Option<SessionFile>, LocalStorage>,
}

impl Saver {
    pub fn new() -> Self {
        Self {
            writer: StoredValue::new_local(Arc::new(Writer::new(path()))),
            writable: StoredValue::new_local(true),
            last: StoredValue::new_local(None),
        }
    }

    /// Sets whether the session file may be written. A damaged file is kept unchanged.
    pub fn set_writable(self, writable: bool) {
        self.writable.set_value(writable);
    }

    /// Saves `session` after [`SAVE_DELAY`], unless it equals the session passed last time.
    ///
    /// The save waits again if the session changes in the meantime. Calls `failed` with the error
    /// message if the write fails.
    pub fn changed(self, session: SessionFile, failed: impl FnOnce(String) + 'static) {
        if !self.writable.get_value() || self.last.with_value(|l| l.as_ref() == Some(&session)) {
            return;
        }
        self.last.set_value(Some(session.clone()));
        let writer = self.writer.get_value();
        let generation = writer.request();
        spawn_local(async move {
            // The wait runs on the shared timer thread so that a stream of changes does not fill
            // the blocking pool.
            crate::state::tasks::sleep(SAVE_DELAY).await;
            if !writer.is_latest(generation) {
                return;
            }
            let result = blocking(move || writer.write(generation, &session)).await;
            let _zone = zgui::reactive::enter_non_reactive_zone();
            if let Err(error) = result {
                failed(error.to_string());
            }
        });
    }

    /// Writes `session` now and waits for the write. This is used while Kirin quits.
    pub async fn flush(self, session: SessionFile) {
        if !self.writable.get_value() {
            return;
        }
        let writer = self.writer.get_value();
        let generation = writer.request();
        let result = blocking(move || writer.write(generation, &session)).await;
        if let Err(error) = result {
            log::warn!(target: "kirin::ui", "Could not save layout on exit: {error}");
        }
    }
}

impl Default for Saver {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(id: u64, kind: &str, state: serde_json::Value) -> PanelRecord {
        PanelRecord {
            id,
            kind: kind.into(),
            state,
        }
    }

    fn session(panels: Vec<PanelRecord>) -> SessionFile {
        SessionFile {
            version: VERSION,
            windows: vec![WindowState {
                width: 800.0,
                height: 600.0,
                layout: Layout {
                    dock: DockState::new(),
                    panels,
                    program_slot: None,
                },
                detached: Vec::new(),
                project_layout: None,
                welcome_layout: None,
            }],
        }
    }

    #[test]
    fn recent_sources_only_come_from_program_panels_and_are_deduplicated() {
        let program = |id, project: serde_json::Value| {
            record(
                id,
                crate::workspace::dock::panel_kinds::PROGRAM,
                serde_json::json!({ "project": project }),
            )
        };
        let file = session(vec![
            program(1, "/binary/one".into()),
            program(2, "/binary/one".into()),
            record(
                3,
                "kirin.companion",
                serde_json::json!({ "project": "/ignore" }),
            ),
            program(4, serde_json::Value::Null),
        ]);
        assert_eq!(file.sources(), [PathBuf::from("/binary/one")]);
    }

    #[test]
    fn duplicate_panel_identities_are_rejected_before_restore() {
        assert!(ids([17, 17].into_iter()).is_err());
        assert!(ids([0].into_iter()).is_err());
        assert_eq!(ids([3, 4].into_iter()).unwrap().len(), 2);
    }
}
