//! Opens files and folders with the desktop's default applications and shows files in the file
//! manager.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use zgui::reactive::blocking;

/// Explains why a folder could not be created or opened.
pub enum Failure {
    /// The folder could not be created, with the error message.
    Create(String),
    /// The file manager could not be started, with the error message.
    Open(String),
}

impl Failure {
    /// Describes the failure as a sentence about `what` (such as "signature folder") at `folder`.
    pub fn describe(&self, what: &str, folder: &Path) -> String {
        let (verb, cause) = match self {
            Self::Create(cause) => ("create", cause),
            Self::Open(cause) => ("open", cause),
        };
        format!("Could not {verb} {what} {}: {cause}", folder.display())
    }
}

/// Opens `path` in the application the desktop chooses for it, such as a folder in the file
/// manager.
///
/// Logs a failure to start the application.
pub fn open(path: &Path) {
    if let Err(error) = launch(path) {
        log::warn!(target: "kirin::ui", "Could not open {}: {error}", path.display());
    }
}

/// Opens `folder` in the file manager, creating it first so that the user can fill it.
///
/// Runs on a worker thread.
///
/// # Errors
///
/// Returns `Failure::Create` if the folder cannot be created, and `Failure::Open` if the file
/// manager cannot start.
pub async fn open_folder(folder: PathBuf) -> Result<(), Failure> {
    blocking(move || {
        std::fs::create_dir_all(&folder).map_err(|error| Failure::Create(error.to_string()))?;
        launch(&folder).map_err(Failure::Open)
    })
    .await
}

/// Shows `path` selected in the file manager.
///
/// Opens the folder that holds it when the file manager cannot select it. Runs on a worker
/// thread.
pub fn reveal(path: &Path) {
    let path = path.to_owned();
    crate::state::tasks::run(async move {
        let shown = blocking({
            let path = path.clone();
            move || reveal_selected(&path)
        })
        .await;
        if !shown {
            open(path.parent().unwrap_or(&path));
        }
    });
}

/// Starts the desktop's opener for `path` without waiting for it.
fn launch(path: &Path) -> Result<(), String> {
    let program = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(windows) {
        "explorer"
    } else {
        "xdg-open"
    };
    let mut child = Command::new(program)
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| error.to_string())?;
    // The opener may outlive this call. A thread of its own waits for it, so the process does
    // not stay a zombie.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// Returns true if the file manager shows `path` selected.
///
/// On Linux, the check sends a request to the file manager's FileManager1 D-Bus service.
fn reveal_selected(path: &Path) -> bool {
    let run = |program: &str, args: &[String]| {
        Command::new(program)
            .args(args)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    };
    let shown = path.display().to_string();
    if cfg!(target_os = "macos") {
        run("open", &["-R".into(), shown])
    } else if cfg!(windows) {
        run("explorer", &[format!("/select,{shown}")])
    } else {
        run(
            "dbus-send",
            &[
                "--session".into(),
                "--print-reply".into(),
                "--dest=org.freedesktop.FileManager1".into(),
                "/org/freedesktop/FileManager1".into(),
                "org.freedesktop.FileManager1.ShowItems".into(),
                format!("array:string:file://{shown}"),
                "string:".into(),
            ],
        )
    }
}
