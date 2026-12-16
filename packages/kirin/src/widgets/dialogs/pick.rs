//! Desktop file pickers on a blocking worker.
//!
//! On Linux, they use the XDG desktop portal.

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

/// Returns the reason why the desktop cannot show a file picker as a message, or `None` if it can.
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
            Ok(false) => Some(tr!("widget-file-picker-no-portal")),
            Err(error) => Some(tr!("widget-file-picker-failed", reason = error.to_string())),
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

/// Shows an Open picker and returns the files chosen. Returns no files if the picker was cancelled.
///
/// When the desktop cannot show a picker, a toast shows the reason, and no files are returned.
pub async fn pick_file(request: PickFile) -> Vec<PathBuf> {
    let chosen = zgui::reactive::blocking(move || {
        if let Some(message) = unavailable() {
            return Err(message);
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
    chosen.unwrap_or_else(|message| {
        report(message);
        Vec::new()
    })
}

/// Shows a Save picker and returns the path chosen, or `None` if the picker was cancelled.
///
/// When the desktop cannot show a picker, a toast shows the reason. The result is `None`.
pub async fn save_file(request: SaveFile) -> Option<PathBuf> {
    let chosen = zgui::reactive::blocking(move || {
        if let Some(message) = unavailable() {
            return Err(message);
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
    chosen.unwrap_or_else(|message| {
        report(message);
        None
    })
}

/// Shows `message`, the reason why no picker could be shown, as an error toast. Without an app, the
/// message is logged instead.
///
/// The toast goes to the window that registered last.
fn report(message: String) {
    match crate::state::App::current() {
        Some(app) => {
            app.notifications
                .show(None, crate::widgets::notifications::Tone::Error, message)
        }
        None => log::error!(target: "kirin::ui", "{message}"),
    }
}
