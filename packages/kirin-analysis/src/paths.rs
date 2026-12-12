//! Resolves the folders where Kirin keeps its files.
//!
//! Each function returns a `kirin` folder inside the matching platform folder from the
//! `dirs` crate.
//!
//! - On Linux, the folders follow the XDG specification, such as `$XDG_CACHE_HOME` or `~/.cache`.
//! - On macOS, the folders are `~/Library/Caches` and `~/Library/Application Support`.
//! - On Windows, the folders are `%LOCALAPPDATA%` and `%APPDATA%`.

use std::path::PathBuf;

const NAME: &str = "kirin";

/// Returns the folder for rebuildable files.
///
/// Files here include the analysis cache, unpacked sources, and generated engine inputs.
/// Without a home folder, it falls back to the temporary folder.
pub fn cache() -> PathBuf {
    let base = dirs::cache_dir().unwrap_or_else(std::env::temp_dir);

    // The Windows cache folder is the local data folder, which also contains state.
    if cfg!(windows) {
        base.join(NAME).join("cache")
    } else {
        base.join(NAME)
    }
}

/// Returns the folder for settings such as preferences, keybindings, and recent files.
pub fn config() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join(NAME)
}

/// Returns the folder for files the user keeps, such as signatures.
pub fn data() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join(NAME)
}

/// Returns the folder for machine-local state such as working copies, logs, and the session.
///
/// On Linux this is the XDG state folder. macOS and Windows have no state folder, so the
/// local application data folder is used instead.
///
/// # Returns
///
/// Returns `None` without a home folder. Working copies must not go to the temporary
/// folder, where the system may clear them.
pub fn state() -> Option<PathBuf> {
    dirs::state_dir()
        .or_else(dirs::data_local_dir)
        .map(|base| base.join(NAME))
}
