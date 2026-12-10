//! Opens binaries, static library members, and raw images, and manages the
//! on-disk cache of automatic analysis results.

use kirin_core::program::Program;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

/// Returns the image identity of the file at `path`.
///
/// # Errors
///
/// Returns an error if the engine cannot read the file.
pub fn source_identity(path: &Path) -> Result<String, String> {
    kirin_analysis::Engine::image_identity(path).map_err(|e| e.to_string())
}

/// A member of a static library, as listed by the engine.
pub use kirin_analysis::archive::Member;

/// Kuna build of the engine this build of Kirin uses, such as `kirin-v1.1016.1`.
pub const SUPPORTED_ENGINE_VERSION: &str = kirin_analysis::ENGINE;

/// Version of the output of Kirin's own analysis, stored with every analysis cache.
///
/// Kirin's own analysis covers function discovery, decoding, and data inference.
/// Raise this version whenever a change would make a fresh analysis differ.
/// A cache is reloaded and saved again repeatedly, so raising this version ensures that
/// results from an earlier analysis cannot outlive the change that invalidates them.
pub const ANALYSIS_VERSION: u32 = 34;

/// Opened program with the metadata stored alongside it in the analysis cache.
#[derive(Serialize, Deserialize)]
pub struct OpenedProgram {
    pub program: Program,

    /// Canonical path of the file the program was read from.
    pub source: PathBuf,

    /// Address selected when the program first opens.
    pub entry: u64,

    /// Version of the engine that produced `program`.
    pub engine_version: String,

    /// `ANALYSIS_VERSION` of the analysis that produced `program`.
    ///
    /// A cache without this field reads as 0 and is rebuilt.
    #[serde(default)]
    pub analysis_version: u32,

    /// Diagnostics from loading and analysis.
    pub notes: Vec<String>,
}

/// Opened program converted into a view, ready to be shown.
pub struct PreparedProgram {
    pub view: crate::program_view::ProgramView,
    pub source: PathBuf,
    pub engine_version: String,
    pub notes: Vec<String>,
}

impl OpenedProgram {
    /// Builds the program view and selects the entry address.
    ///
    /// # Errors
    ///
    /// Returns an error if the view cannot be built from the program.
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

/// Cancellable request that opens, loads, or analyzes programs.
///
/// The methods run the engine and block, so call them on a worker thread.
#[derive(Clone, Default)]
pub struct OpenRequest {
    cancellation: kirin_analysis::Cancellation,
}

/// Returns `true` if importing `path` first needs a raw-image interpretation.
///
/// This is the case when the file has no container header for the loader to read.
/// The check reads only the first bytes of the file, but it still belongs on a worker.
///
/// # Errors
///
/// Returns an error for a Kirin project file, which is opened rather than imported,
/// or if the file cannot be read.
pub fn needs_raw_import(path: &Path) -> Result<bool, String> {
    if crate::project::is_project(path) {
        return Err("This is a Kirin project. Open it with File → Open project…".into());
    }
    kirin_analysis::Engine::has_container_header(path)
        .map(|header| !header)
        .map_err(|e| e.to_string())
}

/// Returns the processors the engine offers for raw images.
///
/// Must run on a worker.
///
/// # Errors
///
/// Returns a message if the engine does not run or cannot read its language definitions.
pub fn raw_targets() -> Result<kirin_core::raw_image::Targets, String> {
    kirin_analysis::Engine::discover()
        .raw_targets(&Default::default())
        .map_err(|e| e.to_string())
}

impl OpenRequest {
    /// Cancels the request, including engine work in progress.
    pub fn cancel(&self) {
        self.cancellation.cancel();
    }

    /// Returns `true` if the request was cancelled.
    pub fn is_cancelled(&self) -> bool {
        self.cancellation.is_cancelled()
    }

    /// Opens the raw image `raw` of `path`, analyzed with `options`.
    ///
    /// - With `options` set to `None`, the image is only loaded.
    /// - A cached analysis with the same interpretation and options is reused.
    /// - Signature files name functions only after background decoding finds them.
    ///
    /// Must run on a worker.
    pub fn run_raw(
        &self,
        path: &Path,
        raw: &kirin_core::raw_image::RawImage,
        options: Option<&kirin_core::analysis::AnalysisOptions>,
    ) -> Result<OpenedProgram, String> {
        let Some(options) = options else {
            return self.loaded_raw(path, raw);
        };
        let image = kirin_analysis::Engine::raw_image_identity(raw).map_err(|e| e.to_string())?;
        if let Ok(cached) = restore_at(&image, Some(path))
            && cached.program.raw_image.as_ref() == Some(raw)
            && cached.program.analysis.as_ref() == Some(options)
        {
            return Ok(cached);
        }
        let opened = self.fresh_raw(path, raw, options)?;
        Ok(saved(opened))
    }

    fn loaded_raw(
        &self,
        path: &Path,
        raw: &kirin_core::raw_image::RawImage,
    ) -> Result<OpenedProgram, String> {
        let result = kirin_analysis::Engine::discover()
            .load_raw(path, raw, &self.cancellation)
            .map_err(|e| e.to_string())?;
        self.opened(result)
    }

    fn fresh_raw(
        &self,
        path: &Path,
        raw: &kirin_core::raw_image::RawImage,
        options: &kirin_core::analysis::AnalysisOptions,
    ) -> Result<OpenedProgram, String> {
        let mut result = kirin_analysis::Engine::discover()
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

    /// Analyzes `program` again from `source`, ignoring its cache.
    ///
    /// This rebuilds the baseline when the project drops a seed that the baseline grew from.
    /// The result takes a later revision than `program`, so it replaces the cache and every
    /// published view. A program that was never analyzed is only loaded again.
    /// Must run on a worker.
    ///
    /// # Errors
    ///
    /// Returns an error if loading or analysis fails, or if the file at `source` is now a
    /// different image.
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

    /// Analyzes `program`, which was only loaded so far, with `options`.
    ///
    /// Reuses the cached analysis if it ran with the same options, and otherwise runs a
    /// fresh analysis. The result takes a later revision than `program`, so it replaces
    /// the loaded baseline in every view. Must run on a worker.
    ///
    /// # Errors
    ///
    /// Returns an error if analysis fails or if the file at `source` is now a different image.
    pub fn analyze(
        &self,
        program: &Program,
        source: &Path,
        options: &kirin_core::analysis::AnalysisOptions,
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

    /// Returns the cached analysis of `image` if it ran with `options` under this engine.
    ///
    /// `None` options match a cache of a program that was only loaded.
    fn cached(
        &self,
        image: &str,
        source: &Path,
        options: Option<&kirin_core::analysis::AnalysisOptions>,
    ) -> Result<Option<OpenedProgram>, String> {
        let Ok(mut cached) = restore_at(image, Some(source)) else {
            return Ok(None);
        };
        if cached.program.analysis.as_ref() != options {
            return Ok(None);
        }
        cached.source = source.canonicalize().map_err(|e| e.to_string())?;
        Ok(Some(cached))
    }

    fn fresh(
        &self,
        source: &Path,
        member: Option<&str>,
        options: &kirin_core::analysis::AnalysisOptions,
    ) -> Result<OpenedProgram, String> {
        let result = kirin_analysis::Engine::discover()
            .analyze_with(source, member, options, &self.cancellation)
            .map_err(|e| e.to_string())?;
        self.derived(result)
    }

    fn loaded(&self, source: &Path, member: Option<&str>) -> Result<OpenedProgram, String> {
        let result = kirin_analysis::Engine::discover()
            .load(source, member, &self.cancellation)
            .map_err(|e| e.to_string())?;
        self.opened(result)
    }

    /// Imports the member `selector` of the static library at `path` with default options.
    ///
    /// A member of a thin archive is the file it names and is imported as that file,
    /// so the project embeds that file instead of the archive. Must run on a worker.
    pub fn import_member(&self, path: &Path, selector: &str) -> Result<OpenedProgram, String> {
        self.import_member_with(path, selector, Some(&Default::default()))
    }

    /// Imports the member `selector` like `import_member`, analyzed with `options`.
    ///
    /// With `options` set to `None`, the member is only loaded.
    pub fn import_member_with(
        &self,
        path: &Path,
        selector: &str,
        options: Option<&kirin_core::analysis::AnalysisOptions>,
    ) -> Result<OpenedProgram, String> {
        match kirin_analysis::archive::thin_member(path, selector).map_err(|e| e.to_string())? {
            Some(file) => self.open(&file, options),
            None => self.open_member(path, selector, options),
        }
    }

    /// Opens the member `selector` of the static library at `path` with default options.
    ///
    /// Must run on a worker.
    pub fn run_member(&self, path: &Path, selector: &str) -> Result<OpenedProgram, String> {
        self.open_member(path, selector, Some(&Default::default()))
    }

    /// Opens the member `selector` of the static library at `path`, analyzed with `options`.
    ///
    /// With `options` set to `None`, the member is only loaded. Must run on a worker.
    pub fn open_member(
        &self,
        path: &Path,
        selector: &str,
        options: Option<&kirin_core::analysis::AnalysisOptions>,
    ) -> Result<OpenedProgram, String> {
        let image =
            kirin_analysis::Engine::member_identity(path, selector).map_err(|e| e.to_string())?;
        self.open_image(&image, path, Some(selector), options)
    }

    fn open_image(
        &self,
        image: &str,
        path: &Path,
        member: Option<&str>,
        options: Option<&kirin_core::analysis::AnalysisOptions>,
    ) -> Result<OpenedProgram, String> {
        let Some(options) = options else {
            return self.loaded(path, member);
        };
        if let Some(cached) = self.cached(image, path, Some(options))? {
            return Ok(cached);
        }
        Ok(saved(self.fresh(path, member, options)?))
    }

    /// Opens a program of an opened project, analyzed the way it was imported.
    ///
    /// A program that the project never analyzed is only loaded.
    ///
    /// # Errors
    ///
    /// Returns an error if opening fails or the source is now interpreted as a different
    /// program.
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

    /// Opens a program of an opened project without waiting for a fresh analysis.
    ///
    /// Uses the cached analysis if it matches how the project analyzed the program.
    /// Otherwise the program is only loaded, and the returned options tell the caller to
    /// analyze it in the background, where the analysis can be cancelled.
    /// Raw images and programs the project never analyzed open through `run_program`.
    /// Must run on a worker.
    ///
    /// # Errors
    ///
    /// Returns an error if opening fails or the source is now interpreted as a different
    /// program.
    pub fn load_program(
        &self,
        program: &crate::project::ProjectProgram,
    ) -> Result<(OpenedProgram, Option<kirin_core::analysis::AnalysisOptions>), String> {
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

    /// Returns the members of the static library at `path`, in archive order.
    pub fn members(&self, path: &Path) -> Result<Vec<kirin_analysis::archive::Member>, String> {
        kirin_analysis::Engine::discover()
            .archive_members(path, &self.cancellation)
            .map_err(|e| e.to_string())
    }

    /// Completes an engine analysis with data inference, the debug layer, and signature
    /// matching.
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

    /// Opens the program at `path` with default analysis options.
    ///
    /// Must run on a worker. This never calls GUI code.
    pub fn run(&self, path: &Path) -> Result<OpenedProgram, String> {
        self.open(path, Some(&Default::default()))
    }

    /// Opens the program at `path`, analyzed with `options`.
    ///
    /// With `options` set to `None`, the program is only loaded. Must run on a worker.
    pub fn open(
        &self,
        path: &Path,
        options: Option<&kirin_core::analysis::AnalysisOptions>,
    ) -> Result<OpenedProgram, String> {
        let started = std::time::Instant::now();
        let image = kirin_analysis::Engine::image_identity(path).map_err(|e| e.to_string())?;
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

/// Returns `true` if `path` is a static library, whose members are imported individually.
///
/// Reads the first bytes of the file, so call it on a worker.
pub fn is_archive(path: &Path) -> bool {
    use std::io::Read;
    let mut header = [0u8; 8];
    std::fs::File::open(path)
        .and_then(|mut file| file.read_exact(&mut header))
        .is_ok_and(|_| kirin_analysis::archive::is_archive(&header))
}

//
// MARK: Cache
//

fn cache_path(image: &str) -> Result<PathBuf, String> {
    let hash = image
        .strip_prefix("sha256:")
        .filter(|hash| hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or("Invalid image identity")?;
    Ok(kirin_analysis::paths::cache()
        .join("analysis-v5")
        .join(format!("{hash}.json")))
}

/// Restores the cached analysis of `image`, reading mapped bytes from its original input.
///
/// # Errors
///
/// Returns an error if the cache is missing or was written by a different engine or
/// analysis version.
pub fn restore(image: &str) -> Result<OpenedProgram, String> {
    restore_at(image, None)
}

/// Restores the cached analysis of `image`, reading mapped bytes from `source`.
///
/// # Errors
///
/// Returns an error if the cache is missing or incompatible, or if `source` no longer
/// provides the mapped bytes.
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
        || opened.engine_version != kirin_analysis::ENGINE
        || opened.analysis_version != ANALYSIS_VERSION
    {
        return Err("Cached analysis is incompatible; reopen the binary to rebuild it".into());
    }

    if let Some(source) = source {
        opened.source = source.canonicalize().map_err(|e| e.to_string())?;
    }

    if opened.program.memory.is_empty() {
        let memory = match &opened.program.raw_image {
            Some(raw) => kirin_analysis::Engine::raw_memory(&opened.source, raw),
            None => kirin_analysis::Engine::loaded_memory(&opened.source, &opened.program),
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

/// Saves `opened` to the analysis cache and returns it.
///
/// A failed save is recorded as a note on `opened`.
fn saved(mut opened: OpenedProgram) -> OpenedProgram {
    if let Err(error) = save_cache(&opened) {
        opened
            .notes
            .push(format!("Analysis cache could not be saved: {error}"));
    }
    opened
}

/// Writes `opened` to the analysis cache for its image.
///
/// The write is skipped if the cache already holds a later revision.
///
/// # Errors
///
/// Returns an error if the image identity is invalid or the file cannot be written.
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
    // Serializing every byte as JSON would dominate open and checkpoint time on large inputs.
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

/// Names placeholder functions of `program` from the signature files in its analysis options.
///
/// - Does nothing if the analysis options list no signature files.
/// - Matches on the decompile server that baseline decompiles of `program` use.
/// - `created` holds starts of user-made functions that the baseline lacks. Their matches
///   are kept so that knowledge composition can name them.
/// - Records every function start and every `created` start in `Program::identified`, and
///   takes a new revision.
/// - Adds notes about unused signature files and failed matching to `notes`.
///
/// # Errors
///
/// Returns an error only if matching was cancelled.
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

    match kirin_analysis::Engine::discover()
        .identify(source, program, created, &types, cancel, background)
    {
        Ok(identified) => {
            notes.extend(identified.notes.iter().cloned());
            kirin_analysis::signatures::apply(program, &identified);
        }
        Err(kirin_analysis::Error::Cancelled) => return Err("Analysis cancelled".into()),
        // The starts still count as matched, so a failure is retried only after new
        // functions are found.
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

/// Returns `true` if some functions still need matching against the signature files.
///
/// This covers placeholder functions of `program` that were never matched, and starts in
/// `created` that were never matched. Raw images grow new functions in the background,
/// and background decoding finds more in any program. `created` holds starts of
/// user-made functions that the baseline lacks.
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
        // A cache without an analysis version must not pass as the current version.
        let mut value = serde_json::to_value(OpenedProgram {
            program: kirin_core::program::sample(),
            source: PathBuf::from("unused"),
            entry: 0x1000,
            engine_version: kirin_analysis::ENGINE.into(),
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
            program: kirin_core::program::sample(),
            source: PathBuf::from("unused"),
            entry: 0x1000,
            engine_version: kirin_analysis::ENGINE.into(),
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
