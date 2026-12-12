//! Desktop file pickers on a blocking worker.
//!
//! Kirin runs the file pickers of the desktop on a blocking worker. On Linux, they use the XDG
//! desktop portal.

use std::path::PathBuf;

/// Options of an Open file picker.
#[derive(Clone, Debug, Default)]
pub struct PickFile {
    pub title: String,
    pub directory: Option<PathBuf>,
    /// Name shown for a file filter, with the extensions that it matches. Extensions have no dots.
    pub filter: Option<(String, Vec<String>)>,
    pub multiple: bool,
}

/// Options of a Save file picker.
#[derive(Clone, Debug, Default)]
pub struct SaveFile {
    pub title: String,
    pub directory: Option<PathBuf>,
    pub name: Option<String>,
    pub filter: Option<(String, Vec<String>)>,
}

/// Returns the reason why the desktop cannot show a file picker, or `None` if it can.
///
/// The picker returns no file both when the user cancels and when it fails, so this check runs
/// first. On Linux, the XDG desktop portal must be running or activatable on the session bus.
fn unavailable() -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        const PORTAL: &str = "org.freedesktop.portal.Desktop";
        let check = || -> Result<bool, zbus::Error> {
            let connection = zbus::blocking::Connection::session()?;
            let bus = zbus::blocking::fdo::DBusProxy::new(&connection)?;
            let name = zbus::names::BusName::try_from(PORTAL)?;
            if bus.name_has_owner(name)? {
                return Ok(true);
            }
            Ok(bus
                .list_activatable_names()?
                .iter()
                .any(|n| n.as_str() == PORTAL))
        };
        match check() {
            Ok(true) => None,
            Ok(false) => Some("the XDG desktop portal is not installed".to_owned()),
            Err(error) => Some(error.to_string()),
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

/// Shows an Open picker and returns the files chosen. Returns no files if the picker was cancelled.
///
/// When the desktop cannot show a picker, a toast gives the reason, and no files are returned.
pub async fn pick_file(request: PickFile) -> Vec<PathBuf> {
    let chosen = zgui::reactive::blocking(move || {
        if let Some(reason) = unavailable() {
            return Err(reason);
        }
        let mut dialog = rfd::FileDialog::new().set_title(&request.title);
        if let Some(directory) = &request.directory {
            dialog = dialog.set_directory(directory);
        }
        if let Some((name, extensions)) = &request.filter {
            dialog = dialog.add_filter(name, extensions);
        }
        Ok(if request.multiple {
            dialog.pick_files().unwrap_or_default()
        } else {
            dialog.pick_file().into_iter().collect()
        })
    })
    .await;
    chosen.unwrap_or_else(|reason| {
        report(&reason);
        Vec::new()
    })
}

/// Shows a Save picker and returns the path chosen, or `None` if the picker was cancelled.
///
/// When the desktop cannot show a picker, a toast shows the reason. The result is `None`.
pub async fn save_file(request: SaveFile) -> Option<PathBuf> {
    let chosen = zgui::reactive::blocking(move || {
        if let Some(reason) = unavailable() {
            return Err(reason);
        }
        let mut dialog = rfd::FileDialog::new().set_title(&request.title);
        if let Some(directory) = &request.directory {
            dialog = dialog.set_directory(directory);
        }
        if let Some(name) = &request.name {
            dialog = dialog.set_file_name(name);
        }
        if let Some((name, extensions)) = &request.filter {
            dialog = dialog.add_filter(name, extensions);
        }
        Ok(dialog.save_file())
    })
    .await;
    chosen.unwrap_or_else(|reason| {
        report(&reason);
        None
    })
}

/// Shows an error toast that says that no picker could be shown. Without an app, the error is
/// logged instead.
///
/// The toast goes to the window that registered last.
fn report(reason: &str) {
    let message = format!("Could not show the file picker: {reason}");
    match crate::state::App::current() {
        Some(app) => app
            .toasts
            .show(None, crate::widgets::alerts::Tone::Error, message),
        None => log::error!(target: "kirin::ui", "{message}"),
    }
}
