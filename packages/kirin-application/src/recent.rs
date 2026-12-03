//! Recently saved or opened project files: workspace history, separate
//! from the projects themselves. Only `.kirin` paths are kept.
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const LIMIT: usize = 12;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RecentFiles {
    version: u32,
    files: Vec<PathBuf>,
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
    pub fn label(&self, path: &Path) -> Option<&(String, String)> {
        self.labels.get(path)
    }
    pub fn set_label(&mut self, path: PathBuf, title: String, detail: String) {
        self.labels.insert(path, (title, detail));
    }
    pub fn files(&self) -> &[PathBuf] {
        &self.files
    }
    pub fn opened(&mut self, path: PathBuf) {
        if path.extension().is_none_or(|ext| ext != "kirin") {
            return;
        }
        self.files.retain(|old| old != &path);
        self.files.insert(0, path);
        self.files.truncate(LIMIT);
        self.labels.retain(|path, _| self.files.contains(path));
    }
    /// Forgets `path`; the file itself is kept.
    pub fn remove(&mut self, path: &Path) {
        self.files.retain(|file| file != path);
        self.labels.remove(path);
    }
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
