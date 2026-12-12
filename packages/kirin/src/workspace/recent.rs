//! Manages the list of recently opened projects. Every window's welcome screen lists them, and
//! Kirin saves the list to `recent-files.json` next to the session file.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use kirin_app::recent::RecentFiles;
use kirin_app::session::Writer;
use kirin_core::raw_image::RawImage;
use zgui::prelude::*;

use crate::workspace::workspaces::Workspaces;

/// Handle to the recent files list, which saves itself to disk on each change.
#[derive(Copy, Clone)]
pub struct Recent {
    pub files: RwSignal<RecentFiles, LocalStorage>,
    writer: StoredValue<Arc<Writer>, LocalStorage>,
    /// False if the file could not be read at startup. Saving stays off then, so that a file that
    /// could not be read is never overwritten.
    writable: StoredValue<bool, LocalStorage>,
    /// True if the file did not exist at startup, in which case `seed` fills the list.
    missing: StoredValue<bool, LocalStorage>,
}

fn path() -> PathBuf {
    crate::workspace::session::path().with_file_name("recent-files.json")
}

impl Recent {
    /// Loads the list from `recent-files.json`, starting empty if the file cannot be read.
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

    /// Fills a missing list with the session's projects, in the order given, and saves it.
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

    /// Writes the list now instead of in the background, for use while Kirin quits.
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

    /// Lists `file` as a recent file, titled by its name.
    ///
    /// The detail line is the raw import's label when `raw` is given, and the file path otherwise.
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

/// Returns the label of a raw import, which is its interpretation followed by its source path.
///
/// The interpretation comes first, so that a long path is the part that gets truncated. An example
/// is `ARM:LE:32:v7:default · Thumb at 0x8000000, /path`. The label reads the target id that `raw`
/// stores. No engine run is needed.
pub fn raw_label(raw: &RawImage, source: &Path) -> String {
    let processor = &raw.target;
    // ARM and Thumb share a processor entry, so that the instruction set is what distinguishes
    // them.
    let mode = match raw.isa.as_deref() {
        Some("thumb") => " · Thumb",
        Some("arm") => " · ARM",
        _ => "",
    };
    // The lowest region address is usually the image's base address.
    let at = raw.regions.iter().map(|r| r.address).min().unwrap_or(0);
    format!("{processor}{mode} at 0x{at:x}, {}", source.display())
}
