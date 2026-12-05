//! Where Kirin keeps its files, in each platform's own folders (the `dirs`
//! crate): on Linux the XDG folders (`$XDG_CACHE_HOME`, else `~/.cache`, and
//! so on), on macOS `~/Library/Caches` and `~/Library/Application Support`,
//! on Windows `%LOCALAPPDATA%` and `%APPDATA%`. Each answer is Kirin's own
//! folder inside the platform's.

use std::path::PathBuf;

const NAME: &str = "kirin";

/// Rebuildable files: the analysis cache, unpacked sources, engine inputs.
/// Without a home folder, the temporary folder.
pub fn cache() -> PathBuf {
    let base = dirs::cache_dir().unwrap_or_else(std::env::temp_dir);
    // Windows' cache folder is its local data folder, which also holds state.
    if cfg!(windows) {
        base.join(NAME).join("cache")
    } else {
        base.join(NAME)
    }
}

/// Settings: preferences, keybindings, recent files.
pub fn config() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join(NAME)
}

/// Files the user keeps: signatures.
pub fn data() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join(NAME)
}

/// What the application keeps between runs on this machine: working
/// copies, logs, the session. Linux's state folder; macOS and Windows have
/// none, so their local application data. `None` without a home folder,
/// since working copies must not go where the system clears them.
pub fn state() -> Option<PathBuf> {
    dirs::state_dir()
        .or_else(dirs::data_local_dir)
        .map(|base| base.join(NAME))
}
