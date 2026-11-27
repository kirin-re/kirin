//! Application-level open operation and replaceable analysis cache.
//! The desktop only receives domain objects, paths, and diagnostics.
use kirin_domain::program::Program;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub fn source_identity(path: &Path) -> Result<String, String> {
    kirin_kuna::Kuna::image_identity(path).map_err(|e| e.to_string())
}
pub const SUPPORTED_ENGINE_VERSION: &str = kirin_kuna::TESTED_VERSION;

#[derive(Serialize, Deserialize)]
pub struct OpenedProgram {
    pub program: Program,
    pub source: PathBuf,
    pub entry: u64,
    pub engine_version: String,
    pub notes: Vec<String>,
}
pub struct PreparedProgram {
    pub view: crate::program_view::ProgramView,
    pub source: PathBuf,
    pub engine_version: String,
    pub notes: Vec<String>,
}
impl OpenedProgram {
    pub fn prepare(self) -> Result<PreparedProgram, String> {
        let mut view =
            crate::program_view::ProgramView::new(self.program).map_err(str::to_owned)?;
        let _ = view.select(self.entry);
        view.navigation.current.location = view.program.location(view.selected_address());
        view.navigation.current.viewport.linear_top = view.selected_address();
        Ok(PreparedProgram {
            view,
            source: self.source,
            engine_version: self.engine_version,
            notes: self.notes,
        })
    }
}
#[derive(Clone, Default)]
pub struct OpenRequest {
    cancellation: kirin_kuna::Cancellation,
}
impl OpenRequest {
    pub fn cancel(&self) {
        self.cancellation.cancel();
    }
    pub fn run_raw(
        &self,
        path: &Path,
        raw: &kirin_domain::raw_image::RawImage,
    ) -> Result<OpenedProgram, String> {
        let image = kirin_kuna::Kuna::raw_image_identity(raw).map_err(|e| e.to_string())?;
        if let Ok(cached) = restore_at(&image, Some(path))
            && cached.program.raw_image.as_ref() == Some(raw)
        {
            kirin_kuna::Kuna::discover()
                .version(&self.cancellation)
                .map_err(|e| e.to_string())?;
            crate::knowledge::Knowledge::load(&cached.program, Some(&cached.source))?;
            return Ok(cached);
        }
        let mut result = kirin_kuna::Kuna::discover()
            .analyze_raw(path, raw, &self.cancellation)
            .map_err(|e| e.to_string())?;
        crate::data_analysis::infer(&mut result.program);
        let mut opened = OpenedProgram {
            program: result.program,
            source: result.input,
            entry: result.entry,
            engine_version: result.engine_version,
            notes: result.notes,
        };
        if self.cancellation.is_cancelled() {
            return Err("Analysis cancelled".into());
        }
        crate::knowledge::Knowledge::load(&opened.program, Some(&opened.source))?;
        if let Err(error) = save_cache(&opened) {
            opened
                .notes
                .push(format!("Analysis cache could not be saved: {error}"));
        }
        Ok(opened)
    }
    /// Must be executed on a worker; this never calls GUI code.
    pub fn run(&self, path: &Path) -> Result<OpenedProgram, String> {
        if path.extension().is_some_and(|ext| ext == "kirin") {
            let project = kirin_project::Store::open(path)
                .and_then(|store| store.snapshot())
                .map_err(|e| e.to_string())?;
            let data = project
                .extensions
                .get("kirin.raw-import")
                .ok_or("This project has no raw import settings")?;
            #[derive(Deserialize)]
            struct Import {
                source: PathBuf,
                settings: kirin_domain::raw_image::RawImage,
            }
            let import: Import =
                serde_json::from_value(data.value.clone()).map_err(|e| e.to_string())?;
            return self.run_raw(&import.source, &import.settings);
        }
        let image = kirin_kuna::Kuna::image_identity(path).map_err(|e| e.to_string())?;
        if let Ok(mut cached) = restore_at(&image, Some(path)) {
            kirin_kuna::Kuna::discover()
                .version(&self.cancellation)
                .map_err(|e| e.to_string())?;
            cached.source = path.canonicalize().map_err(|e| e.to_string())?;
            return Ok(cached);
        }
        let mut result = kirin_kuna::Kuna::discover()
            .analyze_initial(path, &self.cancellation)
            .map_err(|e| e.to_string())?;
        crate::data_analysis::infer(&mut result.program);
        let mut opened = OpenedProgram {
            program: result.program,
            source: result.input,
            entry: result.entry,
            engine_version: result.engine_version,
            notes: result.notes,
        };
        if self.cancellation.is_cancelled() {
            return Err("Analysis cancelled".into());
        }
        if let Err(error) = save_cache(&opened) {
            opened
                .notes
                .push(format!("Analysis cache could not be saved: {error}"));
        }
        Ok(opened)
    }
}
fn cache_path(image: &str) -> Result<PathBuf, String> {
    let hash = image
        .strip_prefix("sha256:")
        .filter(|hash| hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or("Invalid image identity")?;
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))
        .unwrap_or_else(std::env::temp_dir);
    Ok(base.join("kirin/analysis-v4").join(format!("{hash}.json")))
}
pub fn restore(image: &str) -> Result<OpenedProgram, String> {
    match restore_at(image, None) {
        Ok(opened) => Ok(opened),
        Err(error) => {
            let path = crate::knowledge::Knowledge::storage_path(image)?;
            let reopened = OpenRequest::default().run(&path).map_err(|_| error)?;
            if reopened.program.image != image {
                return Err("Project import settings do not match this view".into());
            }
            Ok(reopened)
        }
    }
}
fn restore_at(image: &str, source: Option<&Path>) -> Result<OpenedProgram, String> {
    let data = std::fs::read(cache_path(image)?).map_err(|e| {
        format!("Cached analysis unavailable: {e}. Reopen the binary to rebuild it.")
    })?;
    let mut opened: OpenedProgram =
        serde_json::from_slice(&data).map_err(|e| format!("Invalid analysis cache: {e}"))?;
    if opened.program.image != image || opened.engine_version != kirin_kuna::TESTED_VERSION {
        return Err("Cached analysis is incompatible; reopen the binary to rebuild it".into());
    }
    if let Some(source) = source {
        opened.source = source.canonicalize().map_err(|e| e.to_string())?;
    }
    if opened.program.memory.is_empty() {
        let memory = match &opened.program.raw_image {
            Some(raw) => kirin_kuna::Kuna::raw_memory(&opened.source, raw),
            None => kirin_kuna::Kuna::loaded_memory(&opened.source, image),
        };
        if let Ok(memory) = memory {
            opened.program.memory = memory;
        } else if source.is_some() {
            return Err("Input changed while restoring analysis".into());
        } else {
            opened.notes.push(
                "Original input unavailable or changed; mapped byte backing could not be restored"
                    .into(),
            );
        }
    }
    Ok(opened)
}

pub(crate) fn cached_entry(image: &str) -> Option<u64> {
    #[derive(Deserialize)]
    struct Entry {
        entry: u64,
    }
    serde_json::from_slice::<Entry>(&std::fs::read(cache_path(image).ok()?).ok()?)
        .ok()
        .map(|e| e.entry)
}
pub fn save_cache(opened: &OpenedProgram) -> Result<(), String> {
    save_cache_at(&cache_path(&opened.program.image)?, opened)
}
fn save_cache_at(path: &Path, opened: &OpenedProgram) -> Result<(), String> {
    static WRITES: std::sync::Mutex<Option<std::collections::BTreeMap<PathBuf, u64>>> =
        std::sync::Mutex::new(None);
    let mut guard = WRITES.lock().unwrap();
    let revisions = guard.get_or_insert_with(Default::default);
    if revisions
        .get(path)
        .is_some_and(|r| *r > opened.program.revision)
    {
        return Ok(());
    }

    // Mapped bytes are verified and loaded from the original image on restore.
    // Serializing every byte as JSON dominated opening/checkpoint time on large inputs.
    let cached = OpenedProgram {
        program: Program {
            memory: Vec::new(),
            ..opened.program.clone()
        },
        source: opened.source.clone(),
        entry: opened.entry,
        engine_version: opened.engine_version.clone(),
        notes: opened.notes.clone(),
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let bytes = serde_json::to_vec(&cached).map_err(|e| e.to_string())?;
    crate::session::atomic_write(path, &bytes).map_err(|e| e.to_string())?;
    revisions.insert(path.to_path_buf(), opened.program.revision);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn older_checkpoints_cannot_replace_newer_published_snapshots() {
        let path = std::env::temp_dir().join(format!(
            "kirin-analysis-checkpoint-{}.json",
            std::process::id()
        ));
        let mut opened = OpenedProgram {
            program: kirin_domain::program::sample(),
            source: PathBuf::from("unused"),
            entry: 0x1000,
            engine_version: kirin_kuna::TESTED_VERSION.into(),
            notes: vec![],
        };
        opened.program.revision = 10;
        save_cache_at(&path, &opened).unwrap();
        opened.program.revision = 9;
        save_cache_at(&path, &opened).unwrap();
        let saved: OpenedProgram = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved.program.revision, 10);
        assert!(saved.program.memory.is_empty());
        std::fs::remove_file(path).unwrap();
    }
}
