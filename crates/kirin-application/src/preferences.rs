//! Application display preferences, separate from projects and navigation history.
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub theme: String,
    pub linear_bytes: bool,
    pub linear_comments: bool,
    pub linear_minimap: bool,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            theme: "System".into(),
            linear_bytes: true,
            linear_comments: true,
            linear_minimap: true,
        }
    }
}
pub fn path() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .unwrap_or_else(std::env::temp_dir)
        .join("kirin/preferences.json")
}
pub fn load() -> Result<Preferences, String> {
    match std::fs::read(path()) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|error| format!("Could not read preferences: {error}")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Preferences::default()),
        Err(error) => Err(format!("Could not read preferences: {error}")),
    }
}
