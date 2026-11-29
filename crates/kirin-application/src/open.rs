//! Application-level open operation and replaceable analysis cache.
//! The desktop only receives domain objects, paths, and diagnostics.
use kirin_domain::program::Program;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub fn source_identity(path: &Path) -> Result<String, String> {
    kirin_kuna::Kuna::image_identity(path).map_err(|e| e.to_string())
}
/// A member of a static library, as the engine lists it.
pub use kirin_kuna::archive::Member;
pub const SUPPORTED_ENGINE_VERSION: &str = kirin_kuna::TESTED_VERSION;
/// Version of what Kirin's own analysis produces (function discovery,
/// decoding, crawling, data inference), stored with every analysis cache.
/// Raise it whenever a change would make a fresh analysis differ: a cache
/// keeps being reloaded and saved again, so results from older analysis code
/// would otherwise survive every later fix (bogus functions crawled into a
/// string table did).
pub const ANALYSIS_VERSION: u32 = 14;

#[derive(Serialize, Deserialize)]
pub struct OpenedProgram {
    pub program: Program,
    pub source: PathBuf,
    pub entry: u64,
    pub engine_version: String,
    /// `ANALYSIS_VERSION` of the analysis that produced `program`; caches
    /// written before it existed read as 0 and are rebuilt.
    #[serde(default)]
    pub analysis_version: u32,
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
/// Whether importing `path` first needs a raw-image interpretation: the file
/// has no container header for the loader to read. Reads only the file's
/// first bytes, but still belongs on a worker. Project files are refused:
/// they are opened, not imported.
pub fn needs_raw_import(path: &Path) -> Result<bool, String> {
    if crate::project::is_project(path) {
        return Err("This is a Kirin project. Open it with File → Open project…".into());
    }
    kirin_kuna::Kuna::has_container_header(path)
        .map(|header| !header)
        .map_err(|e| e.to_string())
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
            return Ok(cached);
        }
        let opened = self.fresh_raw(path, raw)?;
        Ok(saved(opened))
    }
    fn fresh_raw(
        &self,
        path: &Path,
        raw: &kirin_domain::raw_image::RawImage,
    ) -> Result<OpenedProgram, String> {
        let mut result = kirin_kuna::Kuna::discover()
            .analyze_raw(path, raw, &self.cancellation)
            .map_err(|e| e.to_string())?;
        // Kuna's string inventory needs object metadata; scan raw bytes instead.
        result.program.evidence.strings = crate::data_analysis::scan_strings(&result.program);
        crate::data_analysis::infer(&mut result.program);
        self.opened(result)
    }
    fn opened(&self, result: kirin_kuna::Analysis) -> Result<OpenedProgram, String> {
        if self.cancellation.is_cancelled() {
            return Err("Analysis cancelled".into());
        }
        Ok(OpenedProgram {
            program: result.program,
            source: result.input,
            entry: result.entry,
            engine_version: result.engine_version,
            analysis_version: ANALYSIS_VERSION,
            notes: result.notes,
        })
    }
    /// A fresh analysis of `program` from `source`, ignoring its cache: the
    /// baseline left when the project drops a seed it grew from. It takes a
    /// later revision than `program`, so it replaces the cache and every
    /// published view. Must be executed on a worker.
    pub fn reanalyze(&self, program: &Program, source: &Path) -> Result<OpenedProgram, String> {
        let kuna = kirin_kuna::Kuna::discover();
        let mut opened = match (&program.member, &program.raw_image) {
            (Some(member), _) => self.derived(
                kuna.analyze_member(source, &member.selector, &self.cancellation)
                    .map_err(|e| e.to_string())?,
            )?,
            (None, Some(raw)) => self.fresh_raw(source, raw)?,
            (None, None) => self.derived(
                kuna.analyze_initial(source, &self.cancellation)
                    .map_err(|e| e.to_string())?,
            )?,
        };
        if opened.program.image != program.image {
            return Err("The program's file changed; reopen it".into());
        }
        opened.program.revision = opened.program.revision.max(program.revision + 1);
        Ok(saved(opened))
    }
    /// The member `selector` of the static library at `path`, as it is
    /// imported: a thin archive's member is the file it names, imported as
    /// that file (the project embeds it, not the archive). Must be executed
    /// on a worker.
    pub fn import_member(&self, path: &Path, selector: &str) -> Result<OpenedProgram, String> {
        match kirin_kuna::archive::thin_member(path, selector).map_err(|e| e.to_string())? {
            Some(file) => self.run(&file),
            None => self.run_member(path, selector),
        }
    }
    /// The member `selector` of the static library at `path`. Must be
    /// executed on a worker.
    pub fn run_member(&self, path: &Path, selector: &str) -> Result<OpenedProgram, String> {
        let image = kirin_kuna::Kuna::member_identity(path, selector).map_err(|e| e.to_string())?;
        if let Ok(mut cached) = restore_at(&image, Some(path)) {
            kirin_kuna::Kuna::discover()
                .version(&self.cancellation)
                .map_err(|e| e.to_string())?;
            cached.source = path.canonicalize().map_err(|e| e.to_string())?;
            return Ok(cached);
        }
        let result = kirin_kuna::Kuna::discover()
            .analyze_member(path, selector, &self.cancellation)
            .map_err(|e| e.to_string())?;
        self.finish(result)
    }
    /// A program of an opened project, analyzed the way it was imported.
    /// Refused when the source is now interpreted as a different program.
    pub fn run_program(
        &self,
        program: &crate::project::ProjectProgram,
    ) -> Result<OpenedProgram, String> {
        let opened = match (&program.member, &program.raw) {
            (Some(selector), _) => self.run_member(&program.source, selector)?,
            (None, Some(raw)) => self.run_raw(&program.source, raw)?,
            (None, None) => self.run(&program.source)?,
        };
        if opened.program.image != program.image {
            return Err("The project's file is interpreted differently now; it cannot be opened with this version of Kirin".into());
        }
        Ok(opened)
    }
    /// The members of the static library at `path`, in archive order.
    pub fn members(&self, path: &Path) -> Result<Vec<kirin_kuna::archive::Member>, String> {
        kirin_kuna::Kuna::discover()
            .archive_members(path, &self.cancellation)
            .map_err(|e| e.to_string())
    }
    fn finish(&self, result: kirin_kuna::Analysis) -> Result<OpenedProgram, String> {
        Ok(saved(self.derived(result)?))
    }
    /// The engine's analysis with Kirin's data inference and debug layer.
    fn derived(&self, mut result: kirin_kuna::Analysis) -> Result<OpenedProgram, String> {
        let wide = crate::data_analysis::scan_utf32(&result.program);
        let strings = &mut result.program.evidence.strings;
        strings.extend(wide);
        strings.sort_by_key(|string| string.address);
        crate::data_analysis::infer(&mut result.program);
        match crate::types::debug::layer(&result.program, &result.input) {
            Ok(debug) => result.program.debug = std::sync::Arc::new(debug),
            Err(error) => result.notes.push(error),
        }
        self.opened(result)
    }
    /// Must be executed on a worker; this never calls GUI code.
    pub fn run(&self, path: &Path) -> Result<OpenedProgram, String> {
        let image = kirin_kuna::Kuna::image_identity(path).map_err(|e| e.to_string())?;
        if let Ok(mut cached) = restore_at(&image, Some(path)) {
            kirin_kuna::Kuna::discover()
                .version(&self.cancellation)
                .map_err(|e| e.to_string())?;
            cached.source = path.canonicalize().map_err(|e| e.to_string())?;
            return Ok(cached);
        }
        let result = kirin_kuna::Kuna::discover()
            .analyze_initial(path, &self.cancellation)
            .map_err(|e| e.to_string())?;
        self.finish(result)
    }
}
/// Whether `path` is a static library, whose members are imported one by
/// one. Reads the file's first bytes; belongs on a worker.
pub fn is_archive(path: &Path) -> bool {
    use std::io::Read;
    let mut header = [0u8; 8];
    std::fs::File::open(path)
        .and_then(|mut file| file.read_exact(&mut header))
        .is_ok_and(|_| kirin_kuna::archive::is_archive(&header))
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
    Ok(base.join("kirin/analysis-v5").join(format!("{hash}.json")))
}
/// The cached analysis of `image`, read from its original input.
pub fn restore(image: &str) -> Result<OpenedProgram, String> {
    restore_at(image, None)
}
/// The cached analysis of `image`, reading mapped bytes from `source`.
pub fn restore_from(image: &str, source: &Path) -> Result<OpenedProgram, String> {
    restore_at(image, Some(source))
}
fn restore_at(image: &str, source: Option<&Path>) -> Result<OpenedProgram, String> {
    let data = std::fs::read(cache_path(image)?).map_err(|e| {
        format!("Cached analysis unavailable: {e}. Reopen the binary to rebuild it.")
    })?;
    let mut opened: OpenedProgram =
        serde_json::from_slice(&data).map_err(|e| format!("Invalid analysis cache: {e}"))?;
    if opened.program.image != image
        || opened.engine_version != kirin_kuna::TESTED_VERSION
        || opened.analysis_version != ANALYSIS_VERSION
    {
        return Err("Cached analysis is incompatible; reopen the binary to rebuild it".into());
    }
    if let Some(source) = source {
        opened.source = source.canonicalize().map_err(|e| e.to_string())?;
    }
    if opened.program.memory.is_empty() {
        let memory = match &opened.program.raw_image {
            Some(raw) => kirin_kuna::Kuna::raw_memory(&opened.source, raw),
            None => kirin_kuna::Kuna::loaded_memory(&opened.source, &opened.program),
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
/// `opened`, cached (a failure is noted on it).
fn saved(mut opened: OpenedProgram) -> OpenedProgram {
    if let Err(error) = save_cache(&opened) {
        opened
            .notes
            .push(format!("Analysis cache could not be saved: {error}"));
    }
    opened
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
        analysis_version: ANALYSIS_VERSION,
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
    fn caches_from_other_analysis_versions_are_not_reused() {
        // A cache written before analysis versions existed has none.
        let mut value = serde_json::to_value(OpenedProgram {
            program: kirin_domain::program::sample(),
            source: PathBuf::from("unused"),
            entry: 0x1000,
            engine_version: kirin_kuna::TESTED_VERSION.into(),
            analysis_version: ANALYSIS_VERSION,
            notes: vec![],
        })
        .unwrap();
        value.as_object_mut().unwrap().remove("analysis_version");
        let old: OpenedProgram = serde_json::from_value(value).unwrap();
        assert_ne!(old.analysis_version, ANALYSIS_VERSION);
    }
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
            analysis_version: ANALYSIS_VERSION,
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
