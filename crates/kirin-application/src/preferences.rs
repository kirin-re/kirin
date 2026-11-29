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
    pub linear_arrows: bool,
    pub engine_memory: EngineMemory,
    pub background_engines: BackgroundEngines,
    pub analysis_memory: AnalysisMemory,
    /// The analysis options a new import starts from (signature files
    /// chosen for one program are not remembered).
    pub analysis: kirin_domain::analysis::AnalysisOptions,
    /// Whether new imports match the files in [`signature_folder`].
    pub use_signature_folder: bool,
    /// Whether the Analysis options dialog opens after each import; when
    /// not, imports are analyzed with the defaults at once.
    pub ask_analysis: bool,
}
/// How much memory Kirin's own analysis may hold before background
/// decoding pauses (`decode::background::Allowance`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "mode", content = "gib")]
pub enum AnalysisMemory {
    #[default]
    Automatic,
    /// At most this many GiB.
    Limit(f64),
    Unlimited,
}
impl AnalysisMemory {
    pub fn allowance(self) -> crate::decode::background::Allowance {
        use crate::decode::background::Allowance;
        match self {
            Self::Automatic => Allowance::Automatic,
            Self::Limit(gib) => Allowance::Limit((gib.max(0.5) * (1u64 << 30) as f64) as u64),
            Self::Unlimited => Allowance::Unlimited,
        }
    }
}
/// Kirin's automatic analysis allowance on this machine, in bytes.
pub fn automatic_analysis_memory() -> Option<u64> {
    crate::decode::background::automatic_allowance()
}
/// How many analysis engines decode in the background at once.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "mode", content = "count")]
pub enum BackgroundEngines {
    /// As many as keep analysis busy, within the cores and memory.
    #[default]
    Automatic,
    /// At most this many, as memory allows.
    Fixed(usize),
}
impl BackgroundEngines {
    pub fn count(self) -> kirin_kuna::EngineCount {
        match self {
            Self::Automatic => kirin_kuna::EngineCount::Automatic,
            Self::Fixed(count) => kirin_kuna::EngineCount::Fixed(count.max(1)),
        }
    }
}
/// How much memory each analysis engine process may use.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "mode", content = "gib")]
pub enum EngineMemory {
    #[default]
    Automatic,
    /// A fixed cap in GiB.
    Limit(f64),
    Unlimited,
}
impl EngineMemory {
    pub fn policy(self) -> kirin_kuna::MemoryPolicy {
        match self {
            Self::Automatic => kirin_kuna::MemoryPolicy::Automatic,
            Self::Limit(gib) => {
                kirin_kuna::MemoryPolicy::Limit((gib.max(0.25) * (1u64 << 30) as f64) as u64)
            }
            Self::Unlimited => kirin_kuna::MemoryPolicy::Unlimited,
        }
    }
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            theme: "System".into(),
            linear_bytes: true,
            linear_comments: true,
            linear_minimap: true,
            linear_arrows: true,
            engine_memory: EngineMemory::Automatic,
            background_engines: BackgroundEngines::Automatic,
            analysis_memory: AnalysisMemory::Automatic,
            analysis: Default::default(),
            use_signature_folder: true,
            ask_analysis: true,
        }
    }
}
/// The cap the automatic engine memory policy would choose now, in bytes.
pub fn automatic_memory_limit() -> Option<u64> {
    kirin_kuna::automatic_limit()
}
/// The most background engines automatic analysis uses.
pub fn engine_ceiling() -> usize {
    kirin_kuna::engine_ceiling()
}
/// Push preferences that live outside the GUI, such as engine limits.
pub fn apply(preferences: &Preferences) {
    kirin_kuna::set_memory_policy(preferences.engine_memory.policy());
    kirin_kuna::set_engine_count(preferences.background_engines.count());
    crate::decode::background::set_allowance(preferences.analysis_memory.allowance());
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

/// Where signature files are kept: every analysis may match those in it
/// and its subfolders, besides files chosen for one program.
pub fn signature_folder() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
        .unwrap_or_else(std::env::temp_dir)
        .join("kirin/signatures")
}

/// The signature files in `folder` and its subfolders (four levels deep),
/// sorted. A missing folder holds none. Reads directories; belongs on a
/// worker.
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
            } else if kirin_domain::analysis::SignatureKind::of(&path).is_some() {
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
