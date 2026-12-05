//! Opens binaries and manages the cached automatic-analysis snapshots.
use kirin_model::program::Program;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

pub fn source_identity(path: &Path) -> Result<String, String> {
    kirin_analysis::Kuna::image_identity(path).map_err(|e| e.to_string())
}
/// A member of a static library, as the engine lists it.
pub use kirin_analysis::archive::Member;
pub const SUPPORTED_ENGINE_VERSION: &str = kirin_analysis::TESTED_VERSION;
/// Version of what Kirin's own analysis produces (function discovery,
/// decoding, crawling, data inference), stored with every analysis cache.
/// Raise it whenever a change would make a fresh analysis differ: a cache
/// keeps being reloaded and saved again, so results from older analysis code
/// would otherwise survive every later fix (bogus functions crawled into a
/// string table did).
pub const ANALYSIS_VERSION: u32 = 26;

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
    cancellation: kirin_analysis::Cancellation,
}
/// Whether importing `path` first needs a raw-image interpretation: the file
/// has no container header for the loader to read. Reads only the file's
/// first bytes, but still belongs on a worker. Project files are refused:
/// they are opened, not imported.
pub fn needs_raw_import(path: &Path) -> Result<bool, String> {
    if crate::project::is_project(path) {
        return Err("This is a Kirin project. Open it with File → Open project…".into());
    }
    kirin_analysis::Kuna::has_container_header(path)
        .map(|header| !header)
        .map_err(|e| e.to_string())
}

impl OpenRequest {
    pub fn cancel(&self) {
        self.cancellation.cancel();
    }
    pub fn is_cancelled(&self) -> bool {
        self.cancellation.is_cancelled()
    }
    /// The raw image `raw` of `path`, analyzed with `options` (raw images
    /// are analyzed at import; their signatures name functions once
    /// background decoding has found them). Must be executed on a worker.
    pub fn run_raw(
        &self,
        path: &Path,
        raw: &kirin_model::raw_image::RawImage,
        options: Option<&kirin_model::analysis::AnalysisOptions>,
    ) -> Result<OpenedProgram, String> {
        let Some(options) = options else {
            return self.loaded_raw(path, raw);
        };
        let image = kirin_analysis::Kuna::raw_image_identity(raw).map_err(|e| e.to_string())?;
        if let Ok(cached) = restore_at(&image, Some(path))
            && cached.program.raw_image.as_ref() == Some(raw)
            && cached.program.analysis.as_ref() == Some(options)
        {
            kirin_analysis::Kuna::discover()
                .version(&self.cancellation)
                .map_err(|e| e.to_string())?;
            return Ok(cached);
        }
        let opened = self.fresh_raw(path, raw, options)?;
        Ok(saved(opened))
    }
    fn loaded_raw(
        &self,
        path: &Path,
        raw: &kirin_model::raw_image::RawImage,
    ) -> Result<OpenedProgram, String> {
        let result = kirin_analysis::Kuna::discover()
            .load_raw(path, raw, &self.cancellation)
            .map_err(|e| e.to_string())?;
        self.opened(result)
    }
    fn fresh_raw(
        &self,
        path: &Path,
        raw: &kirin_model::raw_image::RawImage,
        options: &kirin_model::analysis::AnalysisOptions,
    ) -> Result<OpenedProgram, String> {
        let mut result = kirin_analysis::Kuna::discover()
            .analyze_raw(path, raw, options, &self.cancellation)
            .map_err(|e| e.to_string())?;
        result.program.analysis = Some(options.clone());
        // Kuna's string inventory needs object metadata; scan raw bytes instead.
        result.program.evidence.strings = crate::analysis::data::scan_strings(&result.program);
        crate::analysis::data::infer(&mut result.program);
        self.opened(result)
    }
    fn opened(&self, result: kirin_analysis::Analysis) -> Result<OpenedProgram, String> {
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
    /// published view. A program not yet analyzed is loaded again. Must be
    /// executed on a worker.
    pub fn reanalyze(&self, program: &Program, source: &Path) -> Result<OpenedProgram, String> {
        let mut opened = match (&program.analysis, &program.raw_image) {
            (None, Some(raw)) => self.loaded_raw(source, raw)?,
            (Some(options), Some(raw)) => self.fresh_raw(source, raw, options)?,
            (None, None) => self.loaded(source, member_of(program))?,
            (Some(options), None) => self.fresh(source, member_of(program), options)?,
        };
        if opened.program.image != program.image {
            return Err("The program's file changed; reopen it".into());
        }
        opened.program.revision = opened.program.revision.max(program.revision + 1);
        Ok(match opened.program.analysis {
            Some(_) => saved(opened),
            None => opened,
        })
    }
    /// `program`, only loaded so far, analyzed with `options`: its cached
    /// analysis when that ran with the same options, else a fresh one. It
    /// takes a later revision than `program`, so it replaces the loaded
    /// baseline in every view. Must be executed on a worker.
    pub fn analyze(
        &self,
        program: &Program,
        source: &Path,
        options: &kirin_model::analysis::AnalysisOptions,
    ) -> Result<OpenedProgram, String> {
        let started = std::time::Instant::now();
        let mut opened = match &program.raw_image {
            Some(raw) => self.fresh_raw(source, raw, options),
            None => match self.cached(&program.image, source, Some(options)) {
                Ok(Some(cached)) => Ok(cached),
                Ok(None) => self.fresh(source, member_of(program), options),
                Err(error) => Err(error),
            },
        }
        .inspect_err(|error| {
            if !self.cancellation.is_cancelled() {
                log::warn!(target: "kirin::analysis", "Analysis of {} failed: {error}", program.name);
            }
        })?;
        log::info!(
            target: "kirin::analysis",
            "Analyzed {} in {:.2} s: {} functions",
            program.name,
            started.elapsed().as_secs_f64(),
            opened.program.functions.len()
        );
        if opened.program.image != program.image {
            return Err("The program's file changed; import it again".into());
        }
        opened.program.revision = opened.program.revision.max(program.revision + 1);
        Ok(saved(opened))
    }
    /// The cached analysis of `image` when it ran with `options` (`None`:
    /// loaded only) under this engine.
    fn cached(
        &self,
        image: &str,
        source: &Path,
        options: Option<&kirin_model::analysis::AnalysisOptions>,
    ) -> Result<Option<OpenedProgram>, String> {
        let Ok(mut cached) = restore_at(image, Some(source)) else {
            return Ok(None);
        };
        if cached.program.analysis.as_ref() != options {
            return Ok(None);
        }
        kirin_analysis::Kuna::discover()
            .version(&self.cancellation)
            .map_err(|e| e.to_string())?;
        cached.source = source.canonicalize().map_err(|e| e.to_string())?;
        Ok(Some(cached))
    }
    fn fresh(
        &self,
        source: &Path,
        member: Option<&str>,
        options: &kirin_model::analysis::AnalysisOptions,
    ) -> Result<OpenedProgram, String> {
        let result = kirin_analysis::Kuna::discover()
            .analyze_with(source, member, options, &self.cancellation)
            .map_err(|e| e.to_string())?;
        self.derived(result)
    }
    fn loaded(&self, source: &Path, member: Option<&str>) -> Result<OpenedProgram, String> {
        let result = kirin_analysis::Kuna::discover()
            .load(source, member, &self.cancellation)
            .map_err(|e| e.to_string())?;
        self.opened(result)
    }
    /// The member `selector` of the static library at `path`, as it is
    /// imported: a thin archive's member is the file it names, imported as
    /// that file (the project embeds it, not the archive). Analyzed with
    /// default options. Must be executed on a worker.
    pub fn import_member(&self, path: &Path, selector: &str) -> Result<OpenedProgram, String> {
        self.import_member_with(path, selector, Some(&Default::default()))
    }
    /// As `import_member`, analyzed with `options` (`None`: only loaded).
    pub fn import_member_with(
        &self,
        path: &Path,
        selector: &str,
        options: Option<&kirin_model::analysis::AnalysisOptions>,
    ) -> Result<OpenedProgram, String> {
        match kirin_analysis::archive::thin_member(path, selector).map_err(|e| e.to_string())? {
            Some(file) => self.open(&file, options),
            None => self.open_member(path, selector, options),
        }
    }
    /// The member `selector` of the static library at `path`, analyzed with
    /// default options. Must be executed on a worker.
    pub fn run_member(&self, path: &Path, selector: &str) -> Result<OpenedProgram, String> {
        self.open_member(path, selector, Some(&Default::default()))
    }
    /// The member `selector` of the static library at `path`, analyzed with
    /// `options` (`None`: only loaded). Must be executed on a worker.
    pub fn open_member(
        &self,
        path: &Path,
        selector: &str,
        options: Option<&kirin_model::analysis::AnalysisOptions>,
    ) -> Result<OpenedProgram, String> {
        let image =
            kirin_analysis::Kuna::member_identity(path, selector).map_err(|e| e.to_string())?;
        self.open_image(&image, path, Some(selector), options)
    }
    fn open_image(
        &self,
        image: &str,
        path: &Path,
        member: Option<&str>,
        options: Option<&kirin_model::analysis::AnalysisOptions>,
    ) -> Result<OpenedProgram, String> {
        let Some(options) = options else {
            return self.loaded(path, member);
        };
        if let Some(cached) = self.cached(image, path, Some(options))? {
            return Ok(cached);
        }
        Ok(saved(self.fresh(path, member, options)?))
    }
    /// A program of an opened project, analyzed the way it was imported
    /// (or only loaded, when the project never analyzed it). Refused when
    /// the source is now interpreted as a different program.
    pub fn run_program(
        &self,
        program: &crate::project::ProjectProgram,
    ) -> Result<OpenedProgram, String> {
        let options = program.analysis.as_ref();
        let opened = match (&program.member, &program.raw) {
            (Some(selector), _) => self.open_member(&program.source, selector, options)?,
            (None, Some(raw)) => self.run_raw(&program.source, raw, options)?,
            (None, None) => self.open(&program.source, options)?,
        };
        if opened.program.image != program.image {
            return Err("The project's file is interpreted differently now; it cannot be opened with this version of Kirin".into());
        }
        Ok(opened)
    }
    /// A program of an opened project as it opens at once: its analysis
    /// from the cache when that matches how the project analyzed it, else
    /// only loaded, with the options still to analyze it with (in the
    /// background, where it can be cancelled). Must be executed on a worker.
    pub fn load_program(
        &self,
        program: &crate::project::ProjectProgram,
    ) -> Result<
        (
            OpenedProgram,
            Option<kirin_model::analysis::AnalysisOptions>,
        ),
        String,
    > {
        let (opened, pending) = match (&program.raw, &program.analysis) {
            (Some(_), _) | (None, None) => (self.run_program(program)?, None),
            (None, Some(options)) => {
                match self.cached(&program.image, &program.source, Some(options))? {
                    Some(cached) => (cached, None),
                    None => {
                        let loaded = self.loaded(&program.source, program.member.as_deref())?;
                        (loaded, Some(options.clone()))
                    }
                }
            }
        };
        if opened.program.image != program.image {
            return Err("The project's file is interpreted differently now; it cannot be opened with this version of Kirin".into());
        }
        Ok((opened, pending))
    }
    /// The members of the static library at `path`, in archive order.
    pub fn members(&self, path: &Path) -> Result<Vec<kirin_analysis::archive::Member>, String> {
        kirin_analysis::Kuna::discover()
            .archive_members(path, &self.cancellation)
            .map_err(|e| e.to_string())
    }
    /// The engine's analysis with Kirin's data inference and debug layer.
    fn derived(&self, mut result: kirin_analysis::Analysis) -> Result<OpenedProgram, String> {
        let wide = crate::analysis::data::scan_utf32(&result.program);
        let strings = &mut result.program.evidence.strings;
        strings.extend(wide);
        strings.sort_by_key(|string| string.address);
        crate::analysis::data::infer(&mut result.program);
        match crate::types::debug::layer(&result.program, &result.input) {
            Ok(debug) => {
                result.program.debug = std::sync::Arc::new(debug);
                crate::types::debug::name_functions(&mut result.program);
            }
            Err(error) => result.notes.push(error),
        }
        let (program, notes) = (&mut result.program, &mut result.notes);
        identify(
            program,
            &BTreeSet::new(),
            &result.input,
            notes,
            &self.cancellation,
            false,
        )?;
        self.opened(result)
    }
    /// The program at `path` analyzed with default options. Must be
    /// executed on a worker; this never calls GUI code.
    pub fn run(&self, path: &Path) -> Result<OpenedProgram, String> {
        self.open(path, Some(&Default::default()))
    }
    /// The program at `path`, analyzed with `options` (`None`: only
    /// loaded). Must be executed on a worker.
    pub fn open(
        &self,
        path: &Path,
        options: Option<&kirin_model::analysis::AnalysisOptions>,
    ) -> Result<OpenedProgram, String> {
        let started = std::time::Instant::now();
        let image = kirin_analysis::Kuna::image_identity(path).map_err(|e| e.to_string())?;
        let result = self.open_image(&image, path, None, options);
        match &result {
            Ok(_) => log::info!(
                target: "kirin::import",
                "Loaded {} in {:.2} s",
                path.display(),
                started.elapsed().as_secs_f64()
            ),
            Err(error) if !self.cancellation.is_cancelled() => {
                log::warn!(target: "kirin::import", "Loading {} failed: {error}", path.display())
            }
            Err(_) => {}
        }
        result
    }
}
fn member_of(program: &Program) -> Option<&str> {
    program
        .member
        .as_ref()
        .map(|member| member.selector.as_str())
}
/// Whether `path` is a static library, whose members are imported one by
/// one. Reads the file's first bytes; belongs on a worker.
pub fn is_archive(path: &Path) -> bool {
    use std::io::Read;
    let mut header = [0u8; 8];
    std::fs::File::open(path)
        .and_then(|mut file| file.read_exact(&mut header))
        .is_ok_and(|_| kirin_analysis::archive::is_archive(&header))
}
fn cache_path(image: &str) -> Result<PathBuf, String> {
    let hash = image
        .strip_prefix("sha256:")
        .filter(|hash| hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or("Invalid image identity")?;
    Ok(kirin_analysis::paths::cache()
        .join("analysis-v5")
        .join(format!("{hash}.json")))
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
        || opened.engine_version != kirin_analysis::TESTED_VERSION
        || opened.analysis_version != ANALYSIS_VERSION
    {
        return Err("Cached analysis is incompatible; reopen the binary to rebuild it".into());
    }
    if let Some(source) = source {
        opened.source = source.canonicalize().map_err(|e| e.to_string())?;
    }
    if opened.program.memory.is_empty() {
        let memory = match &opened.program.raw_image {
            Some(raw) => kirin_analysis::Kuna::raw_memory(&opened.source, raw),
            None => kirin_analysis::Kuna::loaded_memory(&opened.source, &opened.program),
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
    let stripped;
    let cached = if opened.program.memory.is_empty() && opened.analysis_version == ANALYSIS_VERSION
    {
        opened
    } else {
        stripped = OpenedProgram {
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
        &stripped
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    crate::session::atomic_write_with(path, |file| {
        use std::io::Write;
        // Checkpoints can exceed a gigabyte; never hold their JSON in memory.
        let mut writer = std::io::BufWriter::with_capacity(64 * 1024, file);
        serde_json::to_writer(&mut writer, cached).map_err(std::io::Error::other)?;
        writer.flush()
    })
    .map_err(|e| e.to_string())?;
    revisions.insert(path.to_path_buf(), opened.program.revision);
    Ok(())
}

/// Names `program`'s placeholder functions from the signature files of its
/// analysis options (none: nothing to do), through the server its baseline
/// decompiles use, and records its starts as matched
/// (`Program::identified`). `created` are starts of functions the user made
/// that the baseline lacks; their matches are kept for composition to name
/// them. Either takes a new revision. Notes say which files were not used
/// and why matching failed.
pub(crate) fn identify(
    program: &mut Program,
    created: &BTreeSet<u64>,
    source: &Path,
    notes: &mut Vec<String>,
    cancel: &kirin_analysis::Cancellation,
    background: bool,
) -> Result<(), String> {
    if program
        .analysis
        .as_ref()
        .is_none_or(|options| options.signatures.is_empty())
    {
        return Ok(());
    }
    let types = crate::decompile::engine_types(program, &program.debug.types);
    match kirin_analysis::Kuna::discover()
        .identify(source, program, created, &types, cancel, background)
    {
        Ok(identified) => {
            notes.extend(identified.notes.iter().cloned());
            kirin_analysis::signatures::apply(program, &identified);
        }
        Err(kirin_analysis::Error::Cancelled) => return Err("Analysis cancelled".into()),
        // Tried all the same: a failure is not retried until new functions
        // are found.
        Err(error) => notes.push(format!("Signature matching failed: {error}")),
    }
    program.identified = program
        .functions
        .iter()
        .map(|f| f.start)
        .chain(created.iter().copied())
        .collect();
    program.revision += 1;
    Ok(())
}

/// Whether `program` has functions its signature files were not matched
/// against yet (raw images grow them in the background; any program's
/// background decoding finds more), or `created` starts (functions the user
/// made, which the baseline lacks) that were not.
pub fn identification_owed(program: &Program, created: &BTreeSet<u64>) -> bool {
    program
        .analysis
        .as_ref()
        .is_some_and(|options| !options.signatures.is_empty())
        && (program.functions.iter().any(|f| {
            kirin_analysis::signatures::is_placeholder(&f.name)
                && !program.identified.contains(&f.start)
        }) || created
            .iter()
            .any(|start| !program.identified.contains(start)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn caches_from_other_analysis_versions_are_not_reused() {
        // A cache written before analysis versions existed has none.
        let mut value = serde_json::to_value(OpenedProgram {
            program: kirin_model::program::sample(),
            source: PathBuf::from("unused"),
            entry: 0x1000,
            engine_version: kirin_analysis::TESTED_VERSION.into(),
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
            program: kirin_model::program::sample(),
            source: PathBuf::from("unused"),
            entry: 0x1000,
            engine_version: kirin_analysis::TESTED_VERSION.into(),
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
        opened.program.memory.clear();
        opened.program.revision = 11;
        save_cache_at(&path, &opened).unwrap();
        assert_eq!(
            std::fs::read(&path).unwrap(),
            serde_json::to_vec(&opened).unwrap()
        );
        std::fs::remove_file(path).unwrap();
    }
}
