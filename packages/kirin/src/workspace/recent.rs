//! Recently opened projects. Every window's welcome screen lists them, and they are saved to
//! `recent-files.json` next to the session file.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use kirin_app::recent::RecentFiles;
use kirin_app::session::Writer;
use kirin_core::raw_image::{RawImage, TARGETS, target_index};
use zgui::prelude::*;

use crate::workspace::workspaces::Workspaces;

#[derive(Copy, Clone)]
pub struct Recent {
    pub files: RwSignal<RecentFiles, LocalStorage>,
    writer: StoredValue<Arc<Writer>, LocalStorage>,
    writable: StoredValue<bool, LocalStorage>,
    /// If true, the file was missing at start, so the session seeds it.
    missing: StoredValue<bool, LocalStorage>,
}

fn path() -> PathBuf {
    crate::workspace::session::path().with_file_name("recent-files.json")
}

impl Recent {
    pub fn load() -> Self {
        let path = path();
        let missing = !path.exists();
        let loaded = RecentFiles::load(&path);
        let writable = loaded.is_ok();
        Self {
            files: RwSignal::new_local(loaded.unwrap_or_default()),
            writer: StoredValue::new_local(Arc::new(Writer::new(path))),
            writable: StoredValue::new_local(writable),
            missing: StoredValue::new_local(missing),
        }
    }

    /// Fills a missing list with the session's projects, oldest last, and saves it.
    pub fn seed(self, sources: Vec<PathBuf>) {
        if !self.missing.get_value() {
            return;
        }
        self.update(|recent| {
            for path in sources.into_iter().rev() {
                recent.opened(path);
            }
        });
    }

    /// Changes the list and saves it.
    pub fn update(self, change: impl FnOnce(&mut RecentFiles)) {
        self.files.update(change);
        self.persist();
    }

    fn persist(self) {
        if !self.writable.get_value() {
            return;
        }
        let writer = self.writer.get_value();
        let generation = writer.request();
        let files = self.files.get_untracked();
        spawn_local(async move {
            let result = blocking(move || writer.write(generation, &files)).await;
            let _zone = zgui::reactive::enter_non_reactive_zone();
            if let Err(error) = result {
                for workspace in Workspaces::get().all() {
                    workspace.warn("recent", "Recent files not saved", error.to_string());
                }
            }
        });
    }

    /// Writes the list now, on the way out.
    pub async fn flush(self) {
        if !self.writable.get_value() {
            return;
        }
        let writer = self.writer.get_value();
        let generation = writer.request();
        let files = self.files.get_untracked();
        if let Err(error) = blocking(move || writer.write(generation, &files)).await {
            log::warn!(target: "kirin::ui", "Could not save recent files on exit: {error}");
        }
    }

    /// Lists a saved project, with its title and what it holds.
    pub fn remember(self, file: &Path, raw: Option<&RawImage>, source: Option<&Path>) {
        let title = file
            .file_stem()
            .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
        let detail = match raw {
            Some(raw) => raw_label(raw, source.unwrap_or(file)),
            None => file.display().to_string(),
        };
        self.update(|recent| {
            recent.opened(file.to_owned());
            recent.set_label(file.to_owned(), title, detail);
        });
    }
}

/// Returns a raw import's interpretation, shown before its path.
///
/// The interpretation comes first so that a long path truncates first, as in "Generic
/// ARM/Thumb v7 little endian · Thumb at 0x8000000, /path".
pub fn raw_label(raw: &RawImage, source: &Path) -> String {
    let processor = target_index(&raw.target)
        .map(|i| TARGETS[i].0)
        .map_or(raw.target.as_str(), |label| {
            label.split_once(" — ").map_or(label, |(name, _)| name)
        });
    // ARM and Thumb share a processor entry; keep them apart.
    let mode = match raw.isa.as_deref() {
        Some("thumb") => " · Thumb",
        Some("arm") => " · ARM",
        _ => "",
    };
    // Where its lowest region is loaded, which is usually the image's base.
    let at = raw.regions.iter().map(|r| r.address).min().unwrap_or(0);
    format!("{processor}{mode} at 0x{at:x}, {}", source.display())
}
