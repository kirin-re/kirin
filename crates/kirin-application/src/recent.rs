//! Recent source paths are workspace history, separate from project knowledge.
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
        if path.as_os_str().is_empty() {
            return;
        }
        self.files.retain(|old| old != &path);
        self.files.insert(0, path);
        self.files.truncate(LIMIT);
        self.labels.retain(|path, _| self.files.contains(path));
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
    fn recency_is_bounded_deduplicated_and_survives_reopen() {
        let mut recent = RecentFiles::default();
        for index in 0..20 {
            recent.opened(PathBuf::from(format!("/binaries/{index}")));
        }
        recent.opened(PathBuf::from("/binaries/10"));
        assert_eq!(recent.files.len(), LIMIT);
        assert_eq!(recent.files[0], Path::new("/binaries/10"));
        assert_eq!(
            recent
                .files
                .iter()
                .filter(|file| **file == Path::new("/binaries/10"))
                .count(),
            1
        );
        let path = std::env::temp_dir().join(format!("kirin-recents-{}.json", std::process::id()));
        recent.set_label(
            PathBuf::from("/binaries/10"),
            "firmware.bin".into(),
            "x86-64 · base 0x4000".into(),
        );
        crate::session::save(&path, &recent).unwrap();
        assert_eq!(
            RecentFiles::load(&path)
                .unwrap()
                .label(Path::new("/binaries/10")),
            recent.label(Path::new("/binaries/10"))
        );
        assert_eq!(RecentFiles::load(&path).unwrap().files, recent.files);
        std::fs::remove_file(path).unwrap();
    }
}
