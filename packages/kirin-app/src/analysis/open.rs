//! Opens binaries, static library members, and raw images, and manages the
//! on-disk cache of automatic analysis results.

use kirin_core::program::Program;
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

// Error for a project program with no file, which only the built-in sample is.
const NO_SOURCE: &str = "This program has no file to open";

/// Kuna build of the engine this build of Kirin uses, such as `kirin-v1.1016.1`.
pub const SUPPORTED_ENGINE_VERSION: &str = kirin_analysis::ENGINE;

/// Version of the output of Kirin's own analysis, stored with every analysis cache.
///
/// Kirin's own analysis covers function discovery, decoding, and data inference.
/// Raise this version whenever a change would make a fresh analysis differ.
/// A cache is reloaded and saved again repeatedly, so raising this version ensures that
/// results from an earlier analysis cannot outlive the change that invalidates them.
///
/// The cache is postcard, which is not self-describing. Raise this version also when a
/// type that `Program` holds changes, or an older cache can read back as wrong values.
pub const ANALYSIS_VERSION: u32 = 35;

/// Opened program with the metadata stored alongside it in the analysis cache.
pub struct OpenedProgram {
    pub program: Program,

    /// Canonical path of the file the program was read from.
    pub source: PathBuf,

    /// Diagnostics from loading and analysis.
    pub notes: Vec<String>,
}

/// Opened program converted into a view, ready to be shown.
pub struct PreparedProgram {
    pub view: crate::program_view::ProgramView,
    pub source: PathBuf,
    pub notes: Vec<String>,
}

impl OpenedProgram {
    /// Builds the program view and selects the entry address.
    ///
    /// # Errors
    ///
    /// Returns an error if the view cannot be built from the program.
    pub fn prepare(self) -> Result<PreparedProgram, String> {
        let entry = self.program.entry;
        let mut view =
            crate::program_view::ProgramView::new(self.program).map_err(str::to_owned)?;
        let _ = view.select(entry);
        view.navigation.current.location = view.program.location(view.selected_address());
        view.navigation.current.viewport.linear_top = view.selected_address();
        Ok(PreparedProgram {
            view,
            source: self.source,
            notes: self.notes,
        })
    }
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

/// Program to open: a file, a member of a static library, or a raw image.
#[derive(Clone, Copy)]
pub enum Target<'a> {
    /// Object file or executable with a container header.
    File(&'a Path),
    /// Member `selector` of the static library at `archive`.
    ArchiveMember {
        archive: &'a Path,
        selector: &'a str,
    },
    /// Raw image `raw`, read from `file`.
    Raw {
        file: &'a Path,
        raw: &'a kirin_core::raw_image::RawImage,
    },
}

impl<'a> Target<'a> {
    /// Returns the target that `program`, read from `source`, was opened from.
    fn of(program: &'a Program, source: &'a Path) -> Self {
        match (&program.raw_image, &program.member) {
            (Some(raw), _) => Self::Raw { file: source, raw },
            (None, Some(member)) => Self::ArchiveMember {
                archive: source,
                selector: &member.selector,
            },
            (None, None) => Self::File(source),
        }
    }

    /// Returns the target of a program of an opened project.
    ///
    /// # Errors
    ///
    /// Returns an error if the program has no file.
    fn of_project(program: &'a crate::project::ProjectProgram) -> Result<Self, String> {
        let source = program.source.as_deref().ok_or(NO_SOURCE)?;
        Ok(match (&program.member, &program.raw) {
            (Some(selector), _) => Self::ArchiveMember {
                archive: source,
                selector,
            },
            (None, Some(raw)) => Self::Raw { file: source, raw },
            (None, None) => Self::File(source),
        })
    }

    fn path(self) -> &'a Path {
        match self {
            Self::File(path) => path,
            Self::ArchiveMember { archive, .. } => archive,
            Self::Raw { file, .. } => file,
        }
    }

    fn member(self) -> Option<&'a str> {
        match self {
            Self::ArchiveMember { selector, .. } => Some(selector),
            Self::File(_) | Self::Raw { .. } => None,
        }
    }

    fn identity(self) -> Result<String, String> {
        match self {
            Self::File(path) => kirin_analysis::Engine::image_identity(path),
            Self::ArchiveMember { archive, selector } => {
                kirin_analysis::Engine::member_identity(archive, selector)
            }
            Self::Raw { raw, .. } => kirin_analysis::Engine::raw_image_identity(raw),
        }
        .map_err(|e| e.to_string())
    }

    /// Returns the file that a member of a thin archive names, which is opened in its place.
    ///
    /// A project then embeds that file instead of the archive.
    fn thin_file(self) -> Result<Option<PathBuf>, String> {
        match self {
            Self::ArchiveMember { archive, selector } => {
                kirin_analysis::archive::thin_member(archive, selector).map_err(|e| e.to_string())
            }
            Self::File(_) | Self::Raw { .. } => Ok(None),
        }
    }
}

/// Cancellable request that opens, loads, or analyzes programs.
///
/// The methods run the engine and block, so call them on a worker thread.
#[derive(Clone, Default)]
pub struct OpenRequest {
    cancellation: kirin_analysis::Cancellation,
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

    /// Loads `target` without analyzing it.
    ///
    /// # Errors
    ///
    /// Returns an error if the engine cannot load the target or the request was cancelled.
    pub fn load(&self, target: Target) -> Result<OpenedProgram, String> {
        let started = std::time::Instant::now();
        let thin = target.thin_file()?;
        let target = thin.as_deref().map_or(target, Target::File);
        self.logged(target, started, self.loaded(target))
    }

    /// Opens `target` analyzed with `options`.
    ///
    /// A cached analysis of the same image with the same options is reused. Otherwise the
    /// target is analyzed and the result is cached. Signature files name functions of a raw
    /// image only after background decoding finds them.
    ///
    /// # Errors
    ///
    /// Returns an error if loading or analysis fails or the request was cancelled.
    pub fn open(
        &self,
        target: Target,
        options: &kirin_core::analysis::AnalysisOptions,
    ) -> Result<OpenedProgram, String> {
        let started = std::time::Instant::now();
        let thin = target.thin_file()?;
        let target = thin.as_deref().map_or(target, Target::File);
        let result =
            target
                .identity()
                .and_then(|image| match self.cached(&image, target, options)? {
                    Some(cached) => Ok(cached),
                    None => Ok(saved(self.fresh(target, options)?)),
                });
        self.logged(target, started, result)
    }

    fn logged(
        &self,
        target: Target,
        started: std::time::Instant,
        result: Result<OpenedProgram, String>,
    ) -> Result<OpenedProgram, String> {
        let path = target.path().display();
        match &result {
            Ok(_) => log::info!(
                target: "kirin::import",
                "Loaded {path} in {:.2} s",
                started.elapsed().as_secs_f64()
            ),
            Err(error) if !self.cancellation.is_cancelled() => {
                log::warn!(target: "kirin::import", "Loading {path} failed: {error}")
            }
            Err(_) => {}
        }
        result
    }

    /// Opens a program of an opened project without waiting for a fresh analysis.
    ///
    /// - A program that the project never analyzed is only loaded.
    /// - A cached analysis is used if it matches how the project analyzed the program.
    /// - Otherwise the program is only loaded, and the returned options tell the caller to
    ///   analyze it in the background, where the analysis can be cancelled.
    ///
    /// # Errors
    ///
    /// Returns an error if the program has no file, opening fails, or the source is now
    /// interpreted as a different program.
    pub fn load_program(
        &self,
        program: &crate::project::ProjectProgram,
    ) -> Result<(OpenedProgram, Option<kirin_core::analysis::AnalysisOptions>), String> {
        let target = Target::of_project(program)?;
        let (opened, pending) = match &program.analysis {
            None => (self.load(target)?, None),
            Some(options) => match self.cached(&program.image, target, options)? {
                Some(cached) => (cached, None),
                None => (self.loaded(target)?, Some(options.clone())),
            },
        };
        if opened.program.image != program.image {
            return Err("The project's file is interpreted differently now; it cannot be opened with this version of Kirin".into());
        }
        Ok((opened, pending))
    }

    /// Analyzes `program`, which was only loaded so far, with `options`.
    ///
    /// Reuses the cached analysis if it ran with the same options, and otherwise runs a
    /// fresh analysis. The result takes a later revision than `program`, so it replaces
    /// the loaded baseline in every view.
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
        let target = Target::of(program, source);
        let mut opened = match self.cached(&program.image, target, options) {
            Ok(Some(cached)) => Ok(cached),
            Ok(None) => self.fresh(target, options),
            Err(error) => Err(error),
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

    /// Analyzes `program` again from `source`, ignoring its cache.
    ///
    /// This rebuilds the baseline when the project drops a seed that the baseline grew from.
    /// The result takes a later revision than `program`, so it replaces the cache and every
    /// published view. A program that was never analyzed is only loaded again.
    ///
    /// # Errors
    ///
    /// Returns an error if loading or analysis fails, or if the file at `source` is now a
    /// different image.
    pub fn reanalyze(&self, program: &Program, source: &Path) -> Result<OpenedProgram, String> {
        let target = Target::of(program, source);
        let mut opened = match &program.analysis {
            None => self.loaded(target)?,
            Some(options) => self.fresh(target, options)?,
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

    /// Returns the members of the static library at `path`, in archive order.
    pub fn members(&self, path: &Path) -> Result<Vec<kirin_analysis::archive::Member>, String> {
        kirin_analysis::Engine::discover()
            .archive_members(path, &self.cancellation)
            .map_err(|e| e.to_string())
    }

    /// Returns the cached analysis of `image` if it ran on `target` with `options`.
    fn cached(
        &self,
        image: &str,
        target: Target,
        options: &kirin_core::analysis::AnalysisOptions,
    ) -> Result<Option<OpenedProgram>, String> {
        let Ok(cached) = restore_at(image, Some(target.path())) else {
            return Ok(None);
        };
        let raw = match target {
            Target::Raw { raw, .. } => Some(raw),
            Target::File(_) | Target::ArchiveMember { .. } => None,
        };
        let matches = cached.program.analysis.as_ref() == Some(options)
            && cached.program.raw_image.as_ref() == raw;
        Ok(matches.then_some(cached))
    }

    fn loaded(&self, target: Target) -> Result<OpenedProgram, String> {
        let engine = kirin_analysis::Engine::discover();
        let result = match target {
            Target::Raw { file, raw } => engine.load_raw(file, raw, &self.cancellation),
            Target::File(_) | Target::ArchiveMember { .. } => {
                engine.load(target.path(), target.member(), &self.cancellation)
            }
        }
        .map_err(|e| e.to_string())?;
        self.opened(result)
    }

    fn fresh(
        &self,
        target: Target,
        options: &kirin_core::analysis::AnalysisOptions,
    ) -> Result<OpenedProgram, String> {
        let engine = kirin_analysis::Engine::discover();
        let Target::Raw { file, raw } = target else {
            let result = engine
                .analyze_with(target.path(), target.member(), options, &self.cancellation)
                .map_err(|e| e.to_string())?;
            return self.derived(result);
        };
        let mut result = engine
            .analyze_raw(file, raw, options, &self.cancellation)
            .map_err(|e| e.to_string())?;
        result.program.analysis = Some(options.clone());
        // Kuna's string inventory needs object metadata; scan raw bytes instead.
        result.program.evidence.strings = kirin_analysis::data::scan_strings(&result.program);
        kirin_analysis::data::infer(&mut result.program);
        self.opened(result)
    }

    fn opened(&self, result: kirin_analysis::Analysis) -> Result<OpenedProgram, String> {
        if self.cancellation.is_cancelled() {
            return Err("Analysis cancelled".into());
        }
        Ok(OpenedProgram {
            program: result.program,
            source: result.input,
            notes: result.notes,
        })
    }

    /// Completes an engine analysis with data inference, the debug layer, and signature
    /// matching.
    fn derived(&self, mut result: kirin_analysis::Analysis) -> Result<OpenedProgram, String> {
        let wide = kirin_analysis::data::scan_utf32(&result.program);
        let strings = &mut result.program.evidence.strings;
        strings.extend(wide);
        strings.sort_by_key(|string| string.address);
        kirin_analysis::data::infer(&mut result.program);

        match crate::types::debug::layer(&result.program, &result.input) {
            Ok(debug) => {
                result.program.set_debug(std::sync::Arc::new(debug));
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

/// Total size of the analysis cache beyond which the least recently used analyses are removed.
const CACHE_BUDGET: u64 = 4 << 30;

/// Extension of a finished cache file, which tells it apart from a write in progress.
const CACHE_EXTENSION: &str = "postcard";

// The folder name holds everything a cache must match besides its image and analysis
// options. A cache in any other `analysis-*` folder can never be used again.
fn cache_path(image: &str) -> Result<PathBuf, String> {
    let hash = image
        .strip_prefix("sha256:")
        .filter(|hash| hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or("Invalid image identity")?;
    Ok(kirin_analysis::paths::cache()
        .join(format!(
            "analysis-{ANALYSIS_VERSION}-{}",
            kirin_analysis::ENGINE
        ))
        .join(format!("{hash}.{CACHE_EXTENSION}")))
}

/// Restores the cached analysis of `image`, reading mapped bytes from its original input.
///
/// # Errors
///
/// Returns an error if no cache for `image` exists for this analysis and engine version.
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
    let mut opened = read_cache(&cache_path(image)?, image)?;
    if let Some(source) = source {
        opened.source = source.canonicalize().map_err(|e| e.to_string())?;
    }

    let memory = match &opened.program.raw_image {
        Some(raw) => kirin_analysis::Engine::raw_memory(&opened.source, raw),
        None => kirin_analysis::Engine::loaded_memory(&opened.source, &opened.program),
    };
    match memory {
        Ok(memory) => opened.program.memory = memory,
        Err(_) if source.is_some() => return Err("Input changed while restoring analysis".into()),
        Err(_) => opened.notes.push(
            "Original input unavailable or changed; mapped byte backing could not be restored"
                .into(),
        ),
    }
    Ok(opened)
}

// Reads the cache at `path` and marks it as recently used.
fn read_cache(path: &Path, image: &str) -> Result<OpenedProgram, String> {
    let data = std::fs::read(path).map_err(|e| {
        format!("Cached analysis unavailable: {e}. Reopen the binary to rebuild it.")
    })?;
    let (mut program, source, notes): (Program, PathBuf, Vec<String>) =
        postcard::from_bytes(&data).map_err(|e| format!("Invalid analysis cache: {e}"))?;
    let debug = program.debug.clone();
    program.set_debug(debug);
    if program.image != image {
        return Err("Cached analysis is for another image; reopen the binary to rebuild it".into());
    }

    // Eviction removes the least recently modified caches first. If the time cannot be
    // updated, this cache is only evicted earlier than its use warrants.
    if let Err(error) = std::fs::File::options()
        .write(true)
        .open(path)
        .and_then(|file| file.set_modified(std::time::SystemTime::now()))
    {
        log::debug!(target: "kirin::analysis", "Could not mark {} as used: {error}", path.display());
    }
    Ok(OpenedProgram {
        program,
        source,
        notes,
    })
}

/// Saves `opened` to the analysis cache and returns it.
///
/// A failed save is recorded as a note on `opened`. A fresh analysis is when the cache grows,
/// so stale and excess caches are removed afterwards.
fn saved(mut opened: OpenedProgram) -> OpenedProgram {
    match cache_path(&opened.program.image) {
        Ok(path) => {
            if let Err(error) = save_cache_at(&path, &opened.program, &opened.source, &opened.notes)
            {
                opened
                    .notes
                    .push(format!("Analysis cache could not be saved: {error}"));
            }
            prune_cache(&kirin_analysis::paths::cache(), &path, CACHE_BUDGET);
        }
        Err(error) => opened
            .notes
            .push(format!("Analysis cache could not be saved: {error}")),
    }
    opened
}

/// Writes the analysis of `program` to the cache for its image.
///
/// Mapped bytes are not written, because a restore reads them from `source` again. The
/// write is skipped if the cache already holds a later revision.
///
/// # Errors
///
/// Returns an error if the image identity is invalid or the file cannot be written.
pub fn save_cache(program: &Program, source: &Path, notes: &[String]) -> Result<(), String> {
    save_cache_at(&cache_path(&program.image)?, program, source, notes)
}

fn save_cache_at(
    path: &Path,
    program: &Program,
    source: &Path,
    notes: &[String],
) -> Result<(), String> {
    static WRITES: std::sync::Mutex<Option<std::collections::BTreeMap<PathBuf, u64>>> =
        std::sync::Mutex::new(None);
    let mut guard = WRITES.lock().unwrap();
    let revisions = guard.get_or_insert_with(Default::default);
    if revisions.get(path).is_some_and(|r| *r > program.revision) {
        return Ok(());
    }

    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }

    crate::session::atomic_write_with(path, |file| {
        use std::io::Write;

        // Caches of large programs reach hundreds of megabytes; never hold one in memory.
        let mut writer = std::io::BufWriter::with_capacity(64 * 1024, file);
        postcard::to_io(&(program, source, notes), &mut writer).map_err(std::io::Error::other)?;
        writer.flush()
    })
    .map_err(|e| e.to_string())?;

    revisions.insert(path.to_path_buf(), program.revision);

    Ok(())
}

// Removes every `analysis-*` folder in `root` other than the one holding `keep`. Then removes
// the least recently used caches beside `keep` until they fit in `budget`. `keep` itself is
// never removed.
fn prune_cache(root: &Path, keep: &Path, budget: u64) {
    let current = keep.parent().expect("a cache file is inside its folder");
    let remove = |path: &Path, result: std::io::Result<()>| {
        if let Err(error) = result {
            log::warn!(target: "kirin::analysis", "Could not remove analysis cache {}: {error}", path.display());
        }
    };

    for entry in std::fs::read_dir(root).into_iter().flatten().flatten() {
        let path = entry.path();
        let stale = path != current
            && entry
                .file_name()
                .to_str()
                .is_some_and(|name| name.starts_with("analysis-"));
        if stale {
            remove(&path, std::fs::remove_dir_all(&path));
        }
    }

    // Only finished caches count. Temporary files belong to writes in progress.
    let mut caches: Vec<(std::time::SystemTime, u64, PathBuf)> = std::fs::read_dir(current)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| {
            entry
                .path()
                .extension()
                .is_some_and(|extension| extension == CACHE_EXTENSION)
        })
        .filter_map(|entry| {
            let metadata = entry.metadata().ok()?;
            Some((metadata.modified().ok()?, metadata.len(), entry.path()))
        })
        .collect();
    caches.sort();
    let mut total: u64 = caches.iter().map(|(_, size, _)| size).sum();
    for (_, size, path) in caches {
        if total <= budget {
            break;
        }
        if path != keep {
            let result = std::fs::remove_file(&path);
            if result.is_ok() {
                total -= size;
            }
            remove(&path, result);
        }
    }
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

    fn folder(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("kirin-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn caches_round_trip_without_mapped_bytes_and_keep_newer_revisions() {
        let directory = folder("analysis-cache");
        let path = directory.join("image.postcard");
        let mut program = kirin_core::program::sample();
        program.entry = 0x1040;
        program.revision = 10;
        program.analysis = Some(kirin_core::analysis::AnalysisOptions {
            lanes: kirin_core::analysis::Lanes::Fixed(2),
            ..Default::default()
        });
        let notes = vec!["note".to_owned()];
        save_cache_at(&path, &program, Path::new("unused"), &notes).unwrap();
        program.revision = 9;
        save_cache_at(&path, &program, Path::new("unused"), &notes).unwrap();

        let restored = read_cache(&path, &program.image).unwrap();
        assert_eq!(restored.program.revision, 10);
        assert_eq!(restored.program.entry, 0x1040);
        assert_eq!(restored.program.analysis, program.analysis);
        assert_eq!(restored.program.functions.len(), program.functions.len());
        assert_eq!(
            restored.program.instructions.len(),
            program.instructions.len()
        );
        assert!(restored.program.memory.is_empty());
        assert_eq!(restored.source, Path::new("unused"));
        assert_eq!(restored.notes, notes);
        assert!(read_cache(&path, "sha256:another").is_err());

        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn pruning_removes_other_versions_and_least_recently_used_caches() {
        let root = folder("analysis-prune");
        let current = root.join("analysis-2-engine");
        let stale = root.join("analysis-1-engine");
        let sources = root.join("sources");
        for directory in [&current, &stale, &sources] {
            std::fs::create_dir_all(directory).unwrap();
        }
        let write = |name: &str, age: u64| {
            let path = current.join(name);
            std::fs::write(&path, [0u8; 100]).unwrap();
            let time = std::time::SystemTime::now() - std::time::Duration::from_secs(age);
            std::fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(time)
                .unwrap();
            path
        };
        let oldest = write("oldest.postcard", 300);
        let kept = write("kept.postcard", 400);
        let recent = write("recent.postcard", 100);
        let temporary = write("writing.tmp-1-0", 500);

        prune_cache(&root, &kept, 250);

        assert!(!stale.exists());
        assert!(sources.exists());
        assert!(kept.exists() && recent.exists() && temporary.exists());
        assert!(!oldest.exists());

        std::fs::remove_dir_all(root).unwrap();
    }
}
