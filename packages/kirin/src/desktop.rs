//! Opening files with desktop applications and showing them in the file manager.
//!

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use zgui::reactive::blocking;

/// Folder that Kirin opens in the file manager so that the user can add files to it.
#[derive(Clone, Copy)]
pub enum Folder {
    /// Folder of library signature files.
    Signatures,
    /// Folder of user themes.
    Themes,
}

/// Reason why a folder could not be created or opened.
pub enum Failure {
    /// The folder could not be created. The field is the error message.
    Create(String),
    /// The file manager could not be started. The field is the error message.
    Open(String),
}

impl Failure {
    /// Describes the failure to create or open `folder`, which is at `path`, as a sentence.
    pub fn describe(&self, folder: Folder, path: &Path) -> String {
        let path = path.display().to_string();
        match (self, folder) {
            (Self::Create(cause), Folder::Signatures) => {
                tr!(
                    "desktop-signature-folder-create-failed",
                    path = path,
                    cause = cause.as_str()
                )
            }
            (Self::Open(cause), Folder::Signatures) => {
                tr!(
                    "desktop-signature-folder-open-failed",
                    path = path,
                    cause = cause.as_str()
                )
            }
            (Self::Create(cause), Folder::Themes) => {
                tr!(
                    "desktop-themes-folder-create-failed",
                    path = path,
                    cause = cause.as_str()
                )
            }
            (Self::Open(cause), Folder::Themes) => {
                tr!(
                    "desktop-themes-folder-open-failed",
                    path = path,
                    cause = cause.as_str()
                )
            }
        }
    }
}

/// Opens `path` in the application that the desktop chooses for it (e.g. a folder in the
/// file manager).
///
/// Logs a failure to start the application.
pub fn open(path: &Path) {
    if let Err(error) = launch(path) {
        log::warn!(target: "kirin::ui", "Could not open {}: {error}", path.display());
    }
}

/// Opens `folder` in the file manager and creates it first so that the user can fill it.
///
/// Runs on a worker thread.
///
/// # Errors
///
/// Returns an error in these cases:
///
/// - Returns `Failure::Create` if the folder cannot be created.
/// - Returns `Failure::Open` if the file manager cannot start.
pub async fn open_folder(folder: PathBuf) -> Result<(), Failure> {
    blocking(move || {
        std::fs::create_dir_all(&folder).map_err(|error| Failure::Create(error.to_string()))?;
        launch(&folder).map_err(Failure::Open)
    })
    .await
}

/// Shows `path` selected in the file manager.
///
/// Opens the containing folder when the file manager cannot select the path. Runs on a worker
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

/// Starts the opener of the desktop for `path` without waiting for it.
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
    // The opener may outlive this call. A separate thread waits for it so that the process does not
    // remain a zombie.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// Returns `true` if the file manager shows `path` selected.
///
/// On Linux, the check sends a request to the FileManager1 D-Bus service of the file manager.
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
