//! Opening binaries, static library members, and raw images.
//!
//! Automatic analysis results for each image are stored in an on-disk cache.

use super::messages::error_text;
use kirin_core::{
    note::Note,
    program::Program,
    raw_image::{EntryPointProblem, RawImageProblem},
};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

//
// MARK: Opened programs
//

/// Returns the content hash of the file at `path`. The hash is the source identity of a raw image.
///
/// # Errors
///
/// Returns an error if the engine cannot read the file.
pub fn source_identity(path: &Path) -> Result<String, String> {
    kirin_analysis::Engine::image_identity(path).map_err(|e| error_text(&e))
}

/// Member of a static library as listed by the engine.
pub use kirin_analysis::archive::Member;

/// Kuna build of the engine that this build of Kirin uses (e.g. `kirin-v1.1016.1`).
pub const SUPPORTED_ENGINE_VERSION: &str = kirin_analysis::ENGINE;

/// Version of Kirin's analysis code. The analysis cache folder is named after it.
///
/// The version applies to the analysis code in Kirin and in `packages/kirin-engine`. Raise it
/// whenever a change would make a fresh analysis differ. A new Kuna build needs no raise, because
/// the cache folder is also named after the engine version.
///
/// Caches persist across sessions. Without a raise, results from older analysis code would still
/// load after the change. The cache is postcard, which is not self-describing. Raise the version
/// too when a type in `Program` changes, because an older cache would then decode into wrong
/// values.
pub const ANALYSIS_VERSION: u32 = 36;

/// Opened program, its source file, and notes about opening it.
pub struct OpenedProgram {
    /// Opened program. Its `analysis` is `None` if the program was only loaded.
    pub program: Program,

    /// Canonical path of the file the program was read from.
    pub source: PathBuf,

    /// Notes for the user about loading and analysis.
    pub notes: Vec<Note>,

    /// If true, this analysis was restored from the on-disk cache.
    pub from_cache: bool,
}

/// Opened program with its view built, ready for a program panel.
pub struct PreparedProgram {
    /// View of the program with the entry address selected.
    pub view: crate::program_view::ProgramView,

    /// Canonical path of the file the program was read from.
    pub source: PathBuf,

    /// Notes for the user about loading and analysis.
    pub notes: Vec<Note>,

    /// If true, this analysis was restored from the on-disk cache.
    pub from_cache: bool,
}

impl OpenedProgram {
    /// Builds the program view, selects the entry address, and moves the navigation to it.
    ///
    /// # Errors
    ///
    /// Returns an error if the view cannot be built from the program.
    pub fn prepare(self) -> Result<PreparedProgram, String> {
        let entry = self.program.entry;
        let mut view = crate::program_view::ProgramView::new(self.program)?;
        let _ = view.select(entry);
        view.navigation.current.location = view.program.location(view.selected_address());
        view.navigation.current.viewport.linear_top = view.selected_address();
        Ok(PreparedProgram {
            view,
            source: self.source,
            notes: self.notes,
            from_cache: self.from_cache,
        })
    }
}

/// Returns `true` if importing `path` needs a raw-image interpretation first.
///
/// This is the case when the file has no container header for the loader to read. The check reads
/// the start of the file from disk, so call it on a worker thread.
///
/// # Errors
///
/// Returns an error for a Kirin project file, which is opened instead of imported, or if the file
/// cannot be read.
pub fn needs_raw_import(path: &Path) -> Result<bool, String> {
    if crate::project::is_project(path) {
        return Err(tr!("open-is-project"));
    }
    kirin_analysis::Engine::has_container_header(path)
        .map(|header| !header)
        .map_err(|e| error_text(&e))
}

/// Returns the processors that the engine offers for raw images.
///
/// The call runs the engine and blocks, so make it on a worker thread.
///
/// # Errors
///
/// Returns a message if the engine does not run or cannot read its language definitions.
pub fn raw_targets() -> Result<kirin_core::raw_image::Targets, String> {
    kirin_analysis::Engine::discover()
        .raw_targets(&Default::default())
        .map_err(|e| error_text(&e))
}

/// Returns a user-facing message explaining why raw image settings cannot be loaded.
pub fn raw_image_problem_text(problem: RawImageProblem) -> String {
    match problem {
        RawImageProblem::UnsupportedTarget => tr!("raw-image-unsupported-target"),
        RawImageProblem::EmptyFile => tr!("raw-image-empty-file"),
        RawImageProblem::NoRegions => tr!("raw-image-no-regions"),
        RawImageProblem::NoExecutableRegion => tr!("raw-image-no-executable-region"),
        RawImageProblem::UnnamedRegion => tr!("raw-image-unnamed-region"),
        RawImageProblem::EmptyRegion => tr!("raw-image-empty-region"),
        RawImageProblem::FileBytesExceedRegion => tr!("raw-image-file-bytes-exceed-region"),
        RawImageProblem::VolatileFileBytes => tr!("raw-image-volatile-file-bytes"),
        RawImageProblem::SourceUnavailable => tr!("raw-image-source-unavailable"),
        RawImageProblem::OutsideFile => tr!("raw-image-outside-file"),
        RawImageProblem::OutsideAddressSpace => tr!("raw-image-outside-address-space"),
        RawImageProblem::Overlap => tr!("raw-image-overlap"),
    }
}

/// Returns a user-facing message explaining why an address cannot be a raw image entry point.
pub fn entry_point_problem_text(problem: EntryPointProblem) -> String {
    match problem {
        EntryPointProblem::NotExecutable => tr!("raw-image-entry-not-executable"),
        EntryPointProblem::Misaligned => tr!("raw-image-entry-misaligned"),
    }
}

//
// MARK: Targets
//

/// Program to open. It is a file, a member of a static library, or a raw image.
#[derive(Clone, Copy)]
pub enum Target<'a> {
    /// Object file or executable with a container header.
    File(&'a Path),
    /// Member `selector` of the static library at `archive`.
    ArchiveMember {
        /// Static library that contains the member.
        archive: &'a Path,
        /// Engine selector of the member (e.g. `name` or `name#K`).
        selector: &'a str,
    },
    /// Raw image `raw`, read from `file`.
    Raw {
        /// File that contains the bytes of the image.
        file: &'a Path,
        /// Import settings of the image (e.g. its processor and memory map).
        raw: &'a kirin_core::raw_image::RawImage,
    },
}

impl<'a> Target<'a> {
    /// Returns the target `program` was opened from. `source` is the file it was read from.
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

    /// Returns the target of a program in an opened project.
    ///
    /// # Errors
    ///
    /// Returns an error if the program has no file.
    fn of_project(program: &'a crate::project::ProjectProgram) -> Result<Self, String> {
        let source = program
            .source
            .as_deref()
            .ok_or_else(|| tr!("open-no-file"))?;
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
        .map_err(|e| error_text(&e))
    }

    /// Returns the member's file path for a thin archive, or `None` for other targets.
    ///
    /// The engine loads that file like any other, so `load` and `open` use it in place of the
    /// archive.
    fn thin_file(self) -> Result<Option<PathBuf>, String> {
        match self {
            Self::ArchiveMember { archive, selector } => {
                kirin_analysis::archive::thin_member(archive, selector).map_err(|e| error_text(&e))
            }
            Self::File(_) | Self::Raw { .. } => Ok(None),
        }
    }
}

//
// MARK: Requests
//

/// Opens, loads, or analyzes programs for one request that the caller can cancel.
///
/// The methods block while the engine runs, so call them on a worker thread.
#[derive(Clone, Default)]
pub struct OpenRequest {
    cancellation: kirin_analysis::Cancellation,
}

impl OpenRequest {
    /// Cancels the request and any engine work in progress.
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
    /// Returns an error if the thin archive cannot be read, the engine cannot load the target, or
    /// the request was cancelled.
    pub fn load(&self, target: Target) -> Result<OpenedProgram, String> {
        let started = std::time::Instant::now();
        let thin = target.thin_file()?;
        let target = thin.as_deref().map_or(target, Target::File);
        self.logged(target, started, self.loaded(target))
    }

    /// Opens `target` and analyzes it with `options`.
    ///
    /// A cached analysis of the same image with the same options is reused. Otherwise, the target
    /// is analyzed and the result cached. The signature files of a raw image are matched later
    /// in background decoding, not during this call.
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

    /// Opens a project's program without waiting for a fresh analysis.
    ///
    /// - A program that the project never analyzed is only loaded.
    /// - A cached analysis is used if it matches the way the project analyzed the program.
    /// - Otherwise, the program is only loaded. The returned options are for analyzing it in the
    ///   background, where the analysis can be cancelled.
    ///
    /// # Errors
    ///
    /// Returns an error if the program has no file, opening fails, or the source is now interpreted
    /// as a different program.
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
            return Err(tr!("open-file-read-differently"));
        }
        Ok((opened, pending))
    }

    /// Analyzes `program`, which was only loaded so far, with `options`.
    ///
    /// Reuses the cached analysis if it ran with the same options, and otherwise runs a fresh
    /// analysis. The result has a later revision than `program` so that it can replace `program` as
    /// a snapshot.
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
            return Err(tr!("file-changed-import-again"));
        }
        opened.program.revision = opened.program.revision.max(program.revision + 1);
        Ok(saved(opened))
    }

    /// Analyzes `program` again from `source` and ignores its cache.
    ///
    /// This rebuilds the baseline when the project drops a seed that the baseline was built from.
    /// The result has a later revision than `program`, and it replaces the old analysis in the
    /// cache. A program that was never analyzed is only loaded again.
    ///
    /// # Errors
    ///
    /// Returns an error if loading or analysis fails, or if the file at `source` is now a different
    /// image.
    pub fn reanalyze(&self, program: &Program, source: &Path) -> Result<OpenedProgram, String> {
        let target = Target::of(program, source);
        let mut opened = match &program.analysis {
            None => self.loaded(target)?,
            Some(options) => self.fresh(target, options)?,
        };
        if opened.program.image != program.image {
            return Err(tr!("file-changed-import-again"));
        }
        opened.program.revision = opened.program.revision.max(program.revision + 1);
        Ok(match opened.program.analysis {
            Some(_) => saved(opened),
            None => opened,
        })
    }

    /// Returns the members of the static library at `path` in archive order.
    pub fn members(&self, path: &Path) -> Result<Vec<kirin_analysis::archive::Member>, String> {
        kirin_analysis::Engine::discover()
            .archive_members(path, &self.cancellation)
            .map_err(|e| error_text(&e))
    }

    /// Returns the cached analysis of `image` if it ran on `target` with `options`.
    ///
    /// A cache that cannot be restored counts as a miss.
    fn cached(
        &self,
        image: &str,
        target: Target,
        options: &kirin_core::analysis::AnalysisOptions,
    ) -> Result<Option<OpenedProgram>, String> {
        let Ok(cached) = restore(image, target.path()) else {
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
        .map_err(|e| error_text(&e))?;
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
                .map_err(|e| error_text(&e))?;
            return self.derived(result);
        };
        let mut result = engine
            .analyze_raw(file, raw, options, &self.cancellation)
            .map_err(|e| error_text(&e))?;
        result.program.analysis = Some(options.clone());
        // Kuna builds the string inventory from the sections of an object file. A raw image has no
        // sections, so Kirin scans its memory instead.
        result.program.evidence.strings = kirin_analysis::data::scan_strings(&result.program);
        kirin_analysis::data::infer(&mut result.program);
        self.opened(result)
    }

    fn opened(&self, result: kirin_analysis::Analysis) -> Result<OpenedProgram, String> {
        if self.cancellation.is_cancelled() {
            return Err(tr!("analysis-cancelled"));
        }
        Ok(OpenedProgram {
            program: result.program,
            source: result.input,
            notes: result.notes,
            from_cache: false,
        })
    }

    /// Completes an engine analysis with wide strings, data inference, debug info, and signatures.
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
            Err(reason) => result.notes.push(Note::DebugInfoUnavailable { reason }),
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

/// Returns `true` if `path` is a static library.
///
/// The members of a static library are imported individually. Returns `false` if the file cannot be read. The check reads the start of the file, so call it on
/// a worker thread.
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

/// Total size in bytes that the caches of one analysis folder may have.
///
/// Pruning removes the least recently used caches once the total exceeds this size.
const CACHE_BUDGET: u64 = 4 << 30;

/// Extension of finished cache files. A write in progress uses a temporary name instead.
const CACHE_EXTENSION: &str = "postcard";

// The folder name is built from the analysis version and the engine version. Caches in any other
// `analysis-*` folder are never read, and pruning removes them.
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

/// Restores the cached analysis of `image` and reads the mapped bytes from `source`.
///
/// # Errors
///
/// Returns an error if the cache is missing or incompatible, or if `source` no longer provides the
/// mapped bytes.
fn restore(image: &str, source: &Path) -> Result<OpenedProgram, String> {
    let mut opened = read_cache(&cache_path(image)?, image)?;
    opened.source = source.canonicalize().map_err(|e| e.to_string())?;
    let memory = match &opened.program.raw_image {
        Some(raw) => kirin_analysis::Engine::raw_memory(&opened.source, raw),
        None => kirin_analysis::Engine::loaded_memory(&opened.source, &opened.program),
    };
    opened.program.memory = memory.map_err(|_| tr!("open-file-changed-while-restoring"))?;
    Ok(opened)
}

// Reads the cache at `path` and marks it as recently used.
fn read_cache(path: &Path, image: &str) -> Result<OpenedProgram, String> {
    let data = std::fs::read(path)
        .map_err(|e| tr!("open-saved-analysis-unusable", error = e.to_string()))?;
    let (mut program, source, notes): (Program, PathBuf, Vec<Note>) =
        postcard::from_bytes(&data)
            .map_err(|e| tr!("open-saved-analysis-unusable", error = e.to_string()))?;
    let debug = program.debug.clone();
    program.set_debug(debug);
    if program.image != image {
        return Err(tr!("open-saved-analysis-other-program"));
    }

    // Pruning removes the least recently modified caches first. If the time cannot be updated, this
    // cache is only removed earlier than its use warrants.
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
        from_cache: true,
    })
}

/// Saves `opened` to the analysis cache and returns it.
///
/// If the save fails, a note is added to `opened`. The call still succeeds. Pruning runs after
/// the write, since the write may leave the folder over its budget.
fn saved(mut opened: OpenedProgram) -> OpenedProgram {
    match cache_path(&opened.program.image) {
        Ok(path) => {
            if let Err(error) = save_cache_at(&path, &opened.program, &opened.source, &opened.notes)
            {
                opened.notes.push(Note::CacheNotSaved { reason: error });
            }
            prune_cache(&kirin_analysis::paths::cache(), &path, CACHE_BUDGET);
        }
        Err(error) => opened.notes.push(Note::CacheNotSaved { reason: error }),
    }
    opened
}

/// Writes the analysis of `program` to the cache for its image.
///
/// Mapped bytes are not written, because a restore reads them from `source` again. The
/// write is skipped if this process already wrote a later revision of the same cache.
///
/// # Errors
///
/// Returns an error if the image identity is invalid or the file cannot be written.
pub fn save_cache(program: &Program, source: &Path, notes: &[Note]) -> Result<(), String> {
    save_cache_at(&cache_path(&program.image)?, program, source, notes)
}

/// Revision that this process last wrote to each cache file.
///
/// The lock is held through each write so that saves never interleave and an older revision never
/// overwrites a newer one.
static CACHE_WRITES: std::sync::Mutex<Option<std::collections::BTreeMap<PathBuf, u64>>> =
    std::sync::Mutex::new(None);

/// Returns the total size in bytes of all `analysis-*` cache folders on disk.
pub fn cache_size() -> u64 {
    let root = kirin_analysis::paths::cache();
    let mut total = 0u64;
    for entry in std::fs::read_dir(root).into_iter().flatten().flatten() {
        let is_cache = entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.starts_with("analysis-"));
        if !is_cache {
            continue;
        }
        for file in std::fs::read_dir(entry.path())
            .into_iter()
            .flatten()
            .flatten()
        {
            if let Ok(meta) = file.metadata()
                && meta.is_file()
            {
                total = total.saturating_add(meta.len());
            }
        }
    }
    total
}

/// Removes all `analysis-*` cache folders on disk.
///
/// # Errors
///
/// Returns an error message if any cache folder cannot be removed.
pub fn clear_cache() -> Result<(), String> {
    let root = kirin_analysis::paths::cache();
    let entries = match std::fs::read_dir(&root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.to_string()),
    };
    let mut guard = CACHE_WRITES.lock().unwrap();
    let mut first_error = None;
    for entry in entries.flatten() {
        let is_cache = entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.starts_with("analysis-"));
        if !is_cache {
            continue;
        }
        if let Err(error) = std::fs::remove_dir_all(entry.path())
            && first_error.is_none()
        {
            first_error = Some(error.to_string());
        }
    }
    if let Some(revisions) = guard.as_mut() {
        revisions.clear();
    }
    match first_error {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

fn save_cache_at(
    path: &Path,
    program: &Program,
    source: &Path,
    notes: &[Note],
) -> Result<(), String> {
    let mut guard = CACHE_WRITES.lock().unwrap();
    let revisions = guard.get_or_insert_with(Default::default);
    if revisions.get(path).is_some_and(|r| *r > program.revision) {
        return Ok(());
    }

    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }

    crate::session::atomic_write_with(path, |file| {
        use std::io::Write;

        // A large program has a large cache, so the cache is streamed to the file instead of being
        // built in memory.
        let mut writer = std::io::BufWriter::with_capacity(64 * 1024, file);
        postcard::to_io(&(program, source, notes), &mut writer).map_err(std::io::Error::other)?;
        writer.flush()
    })
    .map_err(|e| e.to_string())?;

    revisions.insert(path.to_path_buf(), program.revision);

    Ok(())
}

// Removes all `analysis-*` folders in `root` except the one containing `keep`. Then removes the
// least recently used caches in that folder until they fit in `budget`. `keep` is never removed.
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

    // Only finished caches count. Temporary files are writes in progress.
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

//
// MARK: Signature matching
//

/// Names placeholder functions of `program` from the signature files in its analysis options.
///
/// - Does nothing if the analysis options list no signature files.
/// - Runs the matching on the decompile server that the baseline decompilations of `program` use.
/// - `created` contains the starts of user-made functions that the baseline lacks. Their matches
///   are kept so that knowledge composition can name them.
/// - Adds every function start and every `created` start to `Program::identified` and advances the
///   revision.
/// - Adds notes about unused signature files and failed matching to `notes`.
///
/// # Errors
///
/// Returns an error only if matching was cancelled.
pub(crate) fn identify(
    program: &mut Program,
    created: &BTreeSet<u64>,
    source: &Path,
    notes: &mut Vec<Note>,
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
        Err(kirin_analysis::Error::Cancelled) => return Err(tr!("analysis-cancelled")),
        // A failed match still marks the starts as matched, so the match is retried only after new
        // functions are found.
        Err(error) => notes.push(Note::SignatureMatchingFailed {
            failure: (&error).into(),
        }),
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
/// Returns `false` unless the analysis options of `program` list signature files. Otherwise,
/// returns `true` if placeholder functions of `program` or starts in `created` were never matched.
/// `created` contains the start addresses of user-made functions that the baseline lacks.
///
/// Background decoding calls this once its queue drains, because decoding can find more functions
/// in any program, including raw images.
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
        let notes = vec![Note::Overlays { count: 2 }];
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
