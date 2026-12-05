//! Keeps the history of recently saved or opened project files.
//!
//! The history belongs to the workspace, not to any project. Only `.kirin` paths are kept.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Maximum number of files kept in the history.
const LIMIT: usize = 12;

/// Recently used project files, most recent first, with a display label for each file.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RecentFiles {
    version: u32,
    files: Vec<PathBuf>,
    // Title and detail line shown for each file. Only files still in `files` keep a label.
    #[serde(default)]
    labels: std::collections::BTreeMap<PathBuf, (String, String)>,
}

impl Default for RecentFiles {
    fn default() -> Self {
        Self {
            version: 1,
            files: Vec::new(),
            labels: Default::default(),
        }
    }
}

impl RecentFiles {
    /// Loads the history from `path`, or returns an empty history if the file does not exist.
    ///
    /// Duplicates, non-project paths and entries past the limit are dropped while loading.
    ///
    /// # Errors
    ///
    /// Returns an error if the file cannot be read or parsed, or has an unsupported version.
    pub fn load(path: &Path) -> Result<Self, String> {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default());
            }
            Err(error) => return Err(error.to_string()),
        };
        let stored: Self = serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
        if stored.version != 1 {
            return Err("Unsupported recent-file history".into());
        }

        let mut normalized = Self::default();

        for file in stored.files.into_iter().rev() {
            normalized.opened(file);
        }

        normalized.labels = stored.labels;
        normalized
            .labels
            .retain(|path, _| normalized.files.contains(path));

        Ok(normalized)
    }

    /// Returns the title and detail line recorded for `path`.
    pub fn label(&self, path: &Path) -> Option<&(String, String)> {
        self.labels.get(path)
    }

    /// Records the title and detail line shown for `path`.
    pub fn set_label(&mut self, path: PathBuf, title: String, detail: String) {
        self.labels.insert(path, (title, detail));
    }

    /// Returns the files in the history, most recent first.
    pub fn files(&self) -> &[PathBuf] {
        &self.files
    }

    /// Moves `path` to the front of the history, ignoring paths that are not `.kirin` files.
    pub fn opened(&mut self, path: PathBuf) {
        if path.extension().is_none_or(|ext| ext != "kirin") {
            return;
        }
        self.files.retain(|old| old != &path);
        self.files.insert(0, path);
        self.files.truncate(LIMIT);
        self.labels.retain(|path, _| self.files.contains(path));
    }

    /// Removes `path` and its label from the history without touching the file itself.
    pub fn remove(&mut self, path: &Path) {
        self.files.retain(|file| file != path);
        self.labels.remove(path);
    }

    /// Removes every file and label from the history.
    pub fn clear(&mut self) {
        self.files.clear();
        self.labels.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn removing_forgets_one_file_and_its_label() {
        let mut recent = RecentFiles::default();

        for name in ["a", "b", "c"] {
            recent.opened(PathBuf::from(format!("/projects/{name}.kirin")));
        }

        let b = PathBuf::from("/projects/b.kirin");
        recent.set_label(b.clone(), "B".into(), "two programs".into());
        recent.remove(&b);
        assert_eq!(
            recent.files(),
            [
                PathBuf::from("/projects/c.kirin"),
                PathBuf::from("/projects/a.kirin")
            ]
        );
        assert!(recent.label(&b).is_none());

        // Opening it again puts it back first.
        recent.opened(b.clone());
        assert_eq!(recent.files()[0], b);
    }

    #[test]
    fn recency_is_bounded_deduplicated_and_survives_reopen() {
        let mut recent = RecentFiles::default();

        for index in 0..20 {
            recent.opened(PathBuf::from(format!("/projects/{index}.kirin")));
        }

        recent.opened(PathBuf::from("/projects/10.kirin"));
        assert_eq!(recent.files.len(), LIMIT);
        assert_eq!(recent.files[0], Path::new("/projects/10.kirin"));
        assert_eq!(
            recent
                .files
                .iter()
                .filter(|file| **file == Path::new("/projects/10.kirin"))
                .count(),
            1
        );

        let path = std::env::temp_dir().join(format!("kirin-recents-{}.json", std::process::id()));
        recent.set_label(
            PathBuf::from("/projects/10.kirin"),
            "firmware.bin".into(),
            "x86-64 at 0x4000".into(),
        );

        crate::session::save(&path, &recent).unwrap();
        assert_eq!(
            RecentFiles::load(&path)
                .unwrap()
                .label(Path::new("/projects/10.kirin")),
            recent.label(Path::new("/projects/10.kirin"))
        );
        assert_eq!(RecentFiles::load(&path).unwrap().files, recent.files);

        // Binaries are imported, not reopened: they are never listed.
        recent.opened(PathBuf::from("/binaries/tool"));
        assert_eq!(recent.files[0], Path::new("/projects/10.kirin"));
        std::fs::remove_file(path).unwrap();
    }
}
