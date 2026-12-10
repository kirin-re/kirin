//! Loads and applies the user preferences for display, fonts and analysis resources.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// User preferences, stored as `preferences.json` in the config folder.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    /// Name of the selected theme, or `System` to follow the system appearance.
    pub theme: String,
    pub ui_font: FontChoice,
    pub mono_font: FontChoice,

    /// Controls whether the linear listing shows instruction bytes.
    pub linear_bytes: bool,

    /// Controls whether the linear listing shows comments.
    pub linear_comments: bool,

    /// Controls whether the linear listing shows the minimap.
    pub linear_minimap: bool,

    /// Controls whether the linear listing shows branch arrows.
    pub linear_arrows: bool,

    /// Path of the Kuna engine executable, or `None` to search for it.
    pub engine_path: Option<PathBuf>,
    pub engine_memory: EngineMemory,
    pub background_engines: BackgroundEngines,
    pub analysis_memory: AnalysisMemory,

    /// Analysis options that a new import starts from.
    ///
    /// Signature files chosen for a single program are not remembered here.
    pub analysis: kirin_core::analysis::AnalysisOptions,
}

/// Font selection: the bundled font, the platform default, or an installed font family.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "source", content = "family")]
pub enum FontChoice {
    #[default]
    Bundled,
    System,
    Family(String),
}

/// Memory that Kirin analysis may hold before background decoding pauses.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "mode", content = "gib")]
pub enum AnalysisMemory {
    #[default]
    Automatic,

    /// Limit in GiB.
    Limit(f64),
    Unlimited,
}

impl AnalysisMemory {
    /// Returns the background decoding allowance, with a limit of at least 0.5 GiB.
    pub fn allowance(self) -> crate::analysis::decode::background::allowance::Allowance {
        use crate::analysis::decode::background::allowance::Allowance;

        match self {
            Self::Automatic => Allowance::Automatic,
            Self::Limit(gib) => Allowance::Limit((gib.max(0.5) * (1u64 << 30) as f64) as u64),
            Self::Unlimited => Allowance::Unlimited,
        }
    }
}

/// Returns the automatic analysis memory allowance on this machine, in bytes.
pub fn automatic_analysis_memory() -> Option<u64> {
    crate::analysis::decode::background::allowance::automatic_allowance()
}

/// Number of analysis engines that decode in the background at once.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "mode", content = "count")]
pub enum BackgroundEngines {
    /// Runs as many engines as keep analysis busy, within the available cores and memory.
    #[default]
    Automatic,

    /// Runs at most this many engines, as memory allows.
    Fixed(usize),
}

impl BackgroundEngines {
    /// Returns the engine count for `kirin_analysis`, with a fixed count of at least one.
    pub fn count(self) -> kirin_analysis::EngineCount {
        match self {
            Self::Automatic => kirin_analysis::EngineCount::Automatic,
            Self::Fixed(count) => kirin_analysis::EngineCount::Fixed(count.max(1)),
        }
    }
}

/// Memory that each analysis engine process may use.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "mode", content = "gib")]
pub enum EngineMemory {
    #[default]
    Automatic,

    /// Limit in GiB.
    Limit(f64),
    Unlimited,
}

impl EngineMemory {
    /// Returns the engine memory policy, with a limit of at least 0.25 GiB.
    pub fn policy(self) -> kirin_analysis::MemoryPolicy {
        match self {
            Self::Automatic => kirin_analysis::MemoryPolicy::Automatic,
            Self::Limit(gib) => {
                kirin_analysis::MemoryPolicy::Limit((gib.max(0.25) * (1u64 << 30) as f64) as u64)
            }
            Self::Unlimited => kirin_analysis::MemoryPolicy::Unlimited,
        }
    }
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            theme: "System".into(),
            ui_font: FontChoice::System,
            mono_font: FontChoice::Bundled,
            linear_bytes: true,
            linear_comments: true,
            linear_minimap: true,
            linear_arrows: true,
            engine_path: None,
            engine_memory: EngineMemory::Automatic,
            background_engines: BackgroundEngines::Automatic,
            analysis_memory: AnalysisMemory::Automatic,
            analysis: Default::default(),
        }
    }
}

/// Returns the limit that the automatic engine memory policy would choose now, in bytes.
pub fn automatic_memory_limit() -> Option<u64> {
    kirin_analysis::automatic_limit()
}

/// Returns the maximum number of background engines that automatic analysis uses.
pub fn engine_ceiling() -> usize {
    kirin_analysis::engine_ceiling()
}

/// Applies the preferences that take effect outside the GUI, such as engine limits.
pub fn apply(preferences: &Preferences) {
    kirin_analysis::set_engine_path(preferences.engine_path.clone());
    kirin_analysis::set_memory_policy(preferences.engine_memory.policy());
    kirin_analysis::set_engine_count(preferences.background_engines.count());
    crate::analysis::decode::background::allowance::set_allowance(
        preferences.analysis_memory.allowance(),
    );
}

/// Returns the path of the preferences file.
pub fn path() -> PathBuf {
    kirin_analysis::paths::config().join("preferences.json")
}

/// Loads the preferences file, or returns the defaults if it does not exist.
///
/// # Errors
///
/// Returns a message for the user if the file cannot be read or parsed.
pub fn load() -> Result<Preferences, String> {
    match std::fs::read(path()) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|error| format!("Could not read preferences: {error}")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Preferences::default()),
        Err(error) => Err(format!("Could not read preferences: {error}")),
    }
}

/// Returns the shared signature folder.
///
/// Every analysis may match the signature files in this folder and its subfolders, in
/// addition to the files chosen for a single program.
pub fn signature_folder() -> PathBuf {
    kirin_analysis::paths::data().join("signatures")
}

/// Returns the sorted signature files in `folder` and up to four levels of subfolders.
///
/// A missing or unreadable folder yields no files. The call reads the file system, so
/// run it on a worker thread.
pub fn signature_files(folder: &std::path::Path) -> Vec<PathBuf> {
    fn walk(folder: &std::path::Path, depth: usize, found: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(folder) else {
            return;
        };

        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                if depth < 4 {
                    walk(&path, depth + 1, found);
                }
            } else if kirin_core::analysis::SignatureKind::of(&path).is_some() {
                found.push(path);
            }
        }
    }

    let mut found = Vec::new();
    walk(folder, 0, &mut found);
    found.sort();

    found
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn signature_files_are_found_in_nested_folders() {
        let root = std::env::temp_dir().join(format!("kirin-signatures-{}", std::process::id()));
        std::fs::create_dir_all(root.join("x86/rust")).unwrap();

        for name in ["libc.sig", "x86/std.fid", "x86/rust/core.sig", "notes.txt"] {
            std::fs::write(root.join(name), b"").unwrap();
        }
        assert!(signature_files(&root.join("missing")).is_empty());
        let found = signature_files(&root);
        assert_eq!(
            found,
            vec![
                root.join("libc.sig"),
                root.join("x86/rust/core.sig"),
                root.join("x86/std.fid")
            ]
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}
