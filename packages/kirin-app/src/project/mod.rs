//! Creating, opening, and saving projects.
//!
//! A project is a single `.kirin` file per analysis. It contains the user knowledge and the bytes
//! of every file behind program memory.
//!
//! An open project edits a private working copy. Each edit is written to the working copy at once
//! together with its undo history, but the project file changes only when the user saves. Closing a
//! project, saved or not, deletes its working copy. The `working` submodule manages the locks,
//! owners, and recovery of working copies.

mod working;

pub use working::{
    Orphan, Owner, discard, discard_orphan, orphans, orphans_in, recover, recover_in,
    working_directory,
};

use crate::analysis::messages::error_text;
use crate::knowledge::Knowledge;
use kirin_core::{program::Program, raw_image::RawImage};
use kirin_project::{ImageIdentity, SourceFile, Store};
use std::path::{Path, PathBuf};
use working::{new_working_path, record_owner, release, remove_working_files};

//
// MARK: Project files
//

/// File extension of project files.
pub const EXTENSION: &str = "kirin";

/// Returns `true` if `path` is a project file.
///
/// The check reads the SQLite header and application ID instead of trusting the name.
pub fn is_project(path: &Path) -> bool {
    use std::io::Read;
    let mut header = [0u8; 72];
    std::fs::File::open(path)
        .and_then(|mut file| file.read_exact(&mut header))
        .is_ok_and(|_| {
            header.starts_with(b"SQLite format 3\0")
                && u32::from_be_bytes(header[68..72].try_into().unwrap()) == 0x4b49524e
        })
}

/// Returns the folder for unpacked sources.
///
/// Sources are unpacked because the engine reads files by path.
pub fn unpacked_directory() -> PathBuf {
    kirin_analysis::paths::cache().join("sources")
}

/// Folders for working copies and unpacked sources.
///
/// Tests pass their own folders. The application uses [`Directories::standard`].
#[derive(Clone, Debug)]
pub struct Directories {
    /// Folder that contains the working copies of open projects.
    pub working: PathBuf,

    /// Folder that contains the files unpacked from embedded sources.
    pub unpacked: PathBuf,
}

impl Directories {
    /// Returns the folders in the Kirin state and cache directories.
    ///
    /// # Errors
    ///
    /// Returns a message if the working copy folder cannot be determined.
    pub fn standard() -> Result<Self, String> {
        Ok(Self {
            working: working_directory()?,
            unpacked: unpacked_directory(),
        })
    }
}

/// Returns a short display name for each path that still distinguishes files with equal names.
///
/// Each name is the file name with as many parent folders as needed to distinguish it (e.g.
/// `a.o` and `sub/a.o`). VS Code names editor tabs the same way.
pub fn distinct_names(paths: &[&Path]) -> Vec<String> {
    let parts: Vec<Vec<String>> = paths
        .iter()
        .map(|path| {
            path.components()
                .rev()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect()
        })
        .collect();
    let name = |i: usize, depth: usize| {
        let take = depth.min(parts[i].len()).max(1);
        let mut shown: Vec<&str> = parts[i].iter().take(take).map(String::as_str).collect();
        shown.reverse();
        shown
            .iter()
            .collect::<PathBuf>()
            .to_string_lossy()
            .into_owned()
    };
    let mut depth = vec![1; paths.len()];

    loop {
        let names: Vec<String> = (0..paths.len()).map(|i| name(i, depth[i])).collect();
        let mut grew = false;

        for i in 0..paths.len() {
            let clash = (0..paths.len()).any(|j| j != i && names[j] == names[i]);
            if clash && depth[i] < parts[i].len() {
                depth[i] += 1;
                grew = true;
            }
        }
        if !grew {
            return names;
        }
    }
}

/// Returns the description of a project database error for the user.
///
/// SQLite, file system, and JSON errors keep the English text of their library as a detail.
pub fn store_error_text(error: &kirin_project::Error) -> String {
    use kirin_project::Error;
    match error {
        Error::Sql(error) => tr!("project-error-database", detail = error.to_string()),
        Error::Io(error) => tr!("project-error-file", detail = error.to_string()),
        Error::NotAProject { .. } => tr!("project-error-not-a-project"),
        Error::StaleRevision | Error::AssertionChanged => tr!("project-changed-retry"),
        Error::NothingToUndo => tr!("project-error-nothing-to-undo"),
        Error::NothingToRedo => tr!("project-error-nothing-to-redo"),
        Error::HistoryConflict => tr!("project-error-history-conflict"),
        Error::DuplicateKey => tr!("project-error-duplicate-key"),
        Error::UnqualifiedNamespace => tr!("project-error-unqualified-namespace"),
        Error::Payload(error) => tr!("project-error-payload", detail = error.to_string()),
        Error::MissingSource(id) => tr!("project-error-missing-source", id = id.as_str()),
        Error::SourceSizeMismatch => tr!("project-error-source-size-mismatch"),
        Error::SourceTooLarge => tr!("project-error-source-too-large"),
        Error::MissingFileName => tr!("project-error-missing-file-name"),
        Error::RevisionExhausted => tr!("project-error-revision-exhausted"),
    }
}

//
// MARK: Creating
//

fn image_identity(program: &Program, source: Option<&Path>) -> ImageIdentity {
    let primary = program.source_identity();
    ImageIdentity {
        id: program.image.clone(),
        original_path: source
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default(),
        sha256: primary.strip_prefix("sha256:").unwrap_or("").into(),
        processor: program.architecture.clone(),
        processor_version: kirin_analysis::ENGINE.into(),
        abi: "unknown".into(),
        primary_source: primary.starts_with("sha256:").then(|| primary.to_owned()),
    }
}

/// Creates an untitled project for a program just imported from `source`.
///
/// The project embeds the source bytes and any other files that the program needs. Without a
/// source, the project embeds nothing.
///
/// # Errors
///
/// Returns a message if a source file changed since import, a needed file is unavailable, or the
/// working copy cannot be created.
pub fn create(program: &Program, source: Option<&Path>) -> Result<Knowledge, String> {
    create_in(&Directories::standard()?, program, source)
}

/// Creates an untitled project like [`create`], placing its working copy in `dirs`.
///
/// # Errors
///
/// Returns the same errors as [`create`].
pub fn create_in(
    dirs: &Directories,
    program: &Program,
    source: Option<&Path>,
) -> Result<Knowledge, String> {
    let cancel = kirin_analysis::Cancellation::default();
    let file = source
        .map(|source| {
            kirin_analysis::source::verified(source, program.source_identity(), &cancel)
                .map_err(|e| error_text(&e))
                .map(|file| (source, file))
        })
        .transpose()?;
    let embedded = file.as_ref().map(|(path, file)| {
        (
            SourceFile {
                id: file.identity.clone(),
                name: crate::text::file_name(path),
                original_path: path.to_string_lossy().into_owned(),
                size: file.bytes.len() as u64,
            },
            &file.bytes[..],
        )
    });
    let mut identity = image_identity(program, source);
    if embedded.is_none() {
        identity.primary_source = None;
    }
    let others = other_files(program, &cancel)?;
    let mut sources: Vec<(SourceFile, &[u8])> = embedded.into_iter().collect();
    sources.extend(
        others
            .iter()
            .map(|(file, bytes)| (file.clone(), &bytes[..])),
    );
    let working = new_working_path(&dirs.working)?;
    let mut store = Store::create(&working, &sources, &[identity])
        .map_err(|e| tr!("project-not-created", error = store_error_text(&e)))?;
    if let Some(raw) = &program.raw_image {
        let raws = std::collections::BTreeMap::from([(program.image.clone(), raw.clone())]);
        store
            .set_extension(0, RAW_IMPORT, &raw_data(&raws))
            .map_err(|e| store_error_text(&e))?;
    }
    if let Some(options) = &program.analysis {
        let analyses = Analyses {
            images: std::collections::BTreeMap::from([(program.image.clone(), options.clone())]),
            manual: Default::default(),
        };
        store
            .set_extension(
                store.revision().map_err(|e| store_error_text(&e))?,
                ANALYSIS,
                &analysis_data(&analyses),
            )
            .map_err(|e| store_error_text(&e))?;
    }
    if let Some(member) = &program.member {
        let members =
            std::collections::BTreeMap::from([(program.image.clone(), member.selector.clone())]);
        store
            .set_extension(
                store.revision().map_err(|e| store_error_text(&e))?,
                MEMBERS,
                &members_data(&members),
            )
            .map_err(|e| store_error_text(&e))?;
    }
    drop(store);
    if let Some((path, file)) = &file {
        kirin_analysis::source::register(&file.identity, path);
    }
    let knowledge = Knowledge::open_working(&working)?;
    record_owner(
        &working,
        &Owner {
            file: None,
            name: program.name.clone(),
            saved: knowledge.revision(),
        },
    );
    Ok(knowledge)
}

//
// MARK: Raw imports
//

/// Project extension that contains the raw import settings of each image.
///
/// The value has the shape `{"images": {image: settings}}`.
const RAW_IMPORT: &str = "kirin.raw-import";
const RAW_IMPORT_SCHEMA: u32 = 4;

fn raw_data(raws: &std::collections::BTreeMap<String, RawImage>) -> kirin_project::ExtensionData {
    kirin_project::ExtensionData {
        schema: RAW_IMPORT_SCHEMA,
        value: serde_json::json!({ "images": raws }),
    }
}

fn raws_of(
    extensions: &std::collections::BTreeMap<String, kirin_project::ExtensionData>,
) -> Result<std::collections::BTreeMap<String, RawImage>, String> {
    match extensions.get(RAW_IMPORT) {
        Some(data) if data.schema != RAW_IMPORT_SCHEMA => Err(tr!("project-older-version")),
        Some(data) => serde_json::from_value(data.value["images"].clone())
            .map_err(|e| tr!("project-import-settings-invalid", error = e.to_string())),
        None => Ok(Default::default()),
    }
}

// Returns the other files that `program` needs and their bytes:
//
// - Files that the regions of a raw import read, as chosen in the import wizard.
// - Separate debug files the debug info was read from (e.g. a PDB, or a split DWARF file
//   and its dwz supplementary file).
// - The SVD file in the analysis options.
fn other_files(
    program: &Program,
    cancel: &kirin_analysis::Cancellation,
) -> Result<Vec<(SourceFile, kirin_core::bytes::Bytes)>, String> {
    program
        .raw_image
        .iter()
        .flat_map(|raw| raw.other_sources())
        .chain(program.debug.files.iter().map(String::as_str))
        .chain(program.analysis.iter().flat_map(|o| o.svd.as_deref()))
        .map(|id| {
            let path = kirin_analysis::source::location(id)
                .ok_or_else(|| tr!("project-file-unavailable", id = id))?;
            let file = kirin_analysis::source::verified(&path, id, cancel)
                .map_err(|e| format!("{}: {}", path.display(), error_text(&e)))?;
            Ok((
                SourceFile {
                    id: id.to_owned(),
                    name: crate::text::file_name(&path),
                    original_path: path.to_string_lossy().into_owned(),
                    size: file.bytes.len() as u64,
                },
                file.bytes,
            ))
        })
        .collect()
}

//
// MARK: Members
//

/// Project extension that contains the static-library member selector of each image.
///
/// The value has the shape `{"members": {image: selector}}`.
const MEMBERS: &str = "kirin.members";

fn members_data(
    members: &std::collections::BTreeMap<String, String>,
) -> kirin_project::ExtensionData {
    kirin_project::ExtensionData {
        schema: 1,
        value: serde_json::json!({ "members": members }),
    }
}

fn members_of(
    extensions: &std::collections::BTreeMap<String, kirin_project::ExtensionData>,
) -> Result<std::collections::BTreeMap<String, String>, String> {
    match extensions.get(MEMBERS) {
        Some(data) => serde_json::from_value(data.value["members"].clone())
            .map_err(|e| tr!("project-archive-members-invalid", error = e.to_string())),
        None => Ok(Default::default()),
    }
}

//
// MARK: Analyses
//

/// Project extension that contains the analysis options of each image.
///
/// The value has the shape `{"images": {image: options}, "manual": [image]}`.
///
/// - An image missing from `images` is only loaded until the user analyzes it.
/// - An image listed in `manual` is labeled by hand and left unanalyzed on purpose.
const ANALYSIS: &str = "kirin.analysis";

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Analyses {
    #[serde(default)]
    images: std::collections::BTreeMap<String, kirin_core::analysis::AnalysisOptions>,
    #[serde(default)]
    manual: std::collections::BTreeSet<String>,
}

fn analysis_data(analyses: &Analyses) -> kirin_project::ExtensionData {
    kirin_project::ExtensionData {
        schema: 1,
        value: serde_json::to_value(analyses).unwrap_or_default(),
    }
}

fn analyses_of(
    extensions: &std::collections::BTreeMap<String, kirin_project::ExtensionData>,
) -> Result<Analyses, String> {
    match extensions.get(ANALYSIS) {
        Some(data) => serde_json::from_value(data.value.clone())
            .map_err(|e| tr!("project-analysis-options-invalid", error = e.to_string())),
        None => Ok(Default::default()),
    }
}

/// Marks `image` as labeled by hand, or clears that mark if `manual` is false.
///
/// An image labeled by hand opens unanalyzed. Setting or clearing the mark is not an
/// undoable edit.
///
/// # Errors
///
/// Returns a message if the project cannot be read or written.
pub fn set_manual(knowledge: &Knowledge, image: &str, manual: bool) -> Result<Knowledge, String> {
    let mut store = Store::open(knowledge.project_path()).map_err(|e| store_error_text(&e))?;
    let snapshot = store.snapshot().map_err(|e| store_error_text(&e))?;
    let mut analyses = analyses_of(&snapshot.extensions)?;
    let changed = if manual {
        analyses.manual.insert(image.to_owned())
    } else {
        analyses.manual.remove(image)
    };
    if !changed {
        return Ok(knowledge.clone());
    }
    store
        .set_extension(knowledge.revision(), ANALYSIS, &analysis_data(&analyses))
        .map_err(|e| store_error_text(&e))?;
    drop(store);
    Knowledge::open_working(knowledge.project_path())
}

/// Saves the analysis options of `program` and embeds the files that analysis read.
///
/// Files missing from the project are embedded (e.g. the PDB behind the debug info or the SVD file
/// of the options). Saving an analysis also clears the labeled-by-hand mark.
///
/// Does nothing if `program` is not analyzed.
///
/// # Errors
///
/// Returns a message if a needed file is unavailable or changed, or the project cannot be written.
pub fn record_analysis(knowledge: &Knowledge, program: &Program) -> Result<Knowledge, String> {
    let Some(options) = &program.analysis else {
        return Ok(knowledge.clone());
    };
    let cancel = kirin_analysis::Cancellation::default();
    let mut store = Store::open(knowledge.project_path()).map_err(|e| store_error_text(&e))?;
    let snapshot = store.snapshot().map_err(|e| store_error_text(&e))?;
    let mut analyses = analyses_of(&snapshot.extensions)?;

    // An image labeled by hand is not unchanged, so analyzing it clears that mark.
    let unchanged = analyses.images.get(&program.image) == Some(options)
        && !analyses.manual.contains(&program.image);
    let missing: Vec<_> = other_files(program, &cancel)?
        .into_iter()
        .filter(|(file, _)| !snapshot.sources.iter().any(|source| source.id == file.id))
        .collect();
    if unchanged && missing.is_empty() {
        return Ok(knowledge.clone());
    }

    let mut revision = knowledge.revision();

    for (file, bytes) in &missing {
        revision = store.add_source(revision, file, bytes).map_err(|e| {
            tr!(
                "project-analysis-file-not-added",
                error = store_error_text(&e)
            )
        })?;
    }

    if !unchanged {
        analyses
            .images
            .insert(program.image.clone(), options.clone());
        analyses.manual.remove(&program.image);
        store
            .set_extension(revision, ANALYSIS, &analysis_data(&analyses))
            .map_err(|e| store_error_text(&e))?;
    }

    drop(store);

    Knowledge::open_working(knowledge.project_path())
}

//
// MARK: Adding programs
//

/// Adds a program just imported from `source` to an open project.
///
/// The program may be another member of a static library or any other file. Its source and any
/// other files that it needs are embedded unless the project already contains them. Does nothing if
/// the project already contains the image.
///
/// # Errors
///
/// Returns a message if a source file changed, a needed file is unavailable, or the project cannot
/// be written.
pub fn add_program(
    knowledge: &Knowledge,
    program: &Program,
    source: &Path,
) -> Result<Knowledge, String> {
    if knowledge
        .images()
        .iter()
        .any(|image| image.id == program.image)
    {
        return Ok(knowledge.clone());
    }
    let cancel = kirin_analysis::Cancellation::default();
    let file = kirin_analysis::source::verified(source, program.source_identity(), &cancel)
        .map_err(|e| error_text(&e))?;
    let embedded = SourceFile {
        id: file.identity.clone(),
        name: crate::text::file_name(source),
        original_path: source.to_string_lossy().into_owned(),
        size: file.bytes.len() as u64,
    };
    let others = other_files(program, &cancel)?;
    let mut store = Store::open(knowledge.project_path()).map_err(|e| store_error_text(&e))?;
    let snapshot = store.snapshot().map_err(|e| store_error_text(&e))?;
    let mut extensions = Vec::new();
    if let Some(member) = &program.member {
        let mut members = members_of(&snapshot.extensions)?;
        members.insert(program.image.clone(), member.selector.clone());
        extensions.push((MEMBERS, members_data(&members)));
    }
    if let Some(options) = &program.analysis {
        let mut analyses = analyses_of(&snapshot.extensions)?;
        analyses
            .images
            .insert(program.image.clone(), options.clone());
        extensions.push((ANALYSIS, analysis_data(&analyses)));
    }
    if let Some(raw) = &program.raw_image {
        let mut raws = raws_of(&snapshot.extensions)?;
        raws.insert(program.image.clone(), raw.clone());
        extensions.push((RAW_IMPORT, raw_data(&raws)));
    }
    let mut sources: Vec<(&SourceFile, &[u8])> = vec![(&embedded, &file.bytes[..])];
    sources.extend(others.iter().map(|(file, bytes)| (file, &bytes[..])));
    let extensions: Vec<(&str, &kirin_project::ExtensionData)> = extensions
        .iter()
        .map(|(name, data)| (*name, data))
        .collect();
    store
        .add_image(
            knowledge.revision(),
            &image_identity(program, Some(source)),
            &sources,
            &extensions,
        )
        .map_err(|e| tr!("project-program-not-added", error = store_error_text(&e)))?;
    drop(store);
    kirin_analysis::source::register(&file.identity, source);
    Knowledge::open_working(knowledge.project_path())
}

/// Removes `image` from an open project.
///
/// Refuses to remove the last remaining program of a project. Does nothing if `image` is not in
/// the project.
///
/// # Errors
///
/// Returns a message if `image` is the last program in the project or the project cannot be
/// written.
pub fn remove_program(knowledge: &Knowledge, image: &str) -> Result<Knowledge, String> {
    let images = knowledge.images();
    if !images.iter().any(|entry| entry.id == image) {
        return Ok(knowledge.clone());
    }
    if images.len() <= 1 {
        return Err(tr!("project-program-last"));
    }
    let mut store = Store::open(knowledge.project_path()).map_err(|e| store_error_text(&e))?;
    let snapshot = store.snapshot().map_err(|e| store_error_text(&e))?;
    let mut extensions = Vec::new();
    let mut members = members_of(&snapshot.extensions)?;
    if members.remove(image).is_some() {
        extensions.push((MEMBERS, members_data(&members)));
    }
    let mut analyses = analyses_of(&snapshot.extensions)?;
    if analyses.images.remove(image).is_some() {
        extensions.push((ANALYSIS, analysis_data(&analyses)));
    }
    let mut raws = raws_of(&snapshot.extensions)?;
    if raws.remove(image).is_some() {
        extensions.push((RAW_IMPORT, raw_data(&raws)));
    }
    let extensions: Vec<(&str, &kirin_project::ExtensionData)> = extensions
        .iter()
        .map(|(name, data)| (*name, data))
        .collect();
    store
        .remove_image(knowledge.revision(), image, &extensions)
        .map_err(|e| tr!("project-program-not-removed", error = store_error_text(&e)))?;
    drop(store);
    Knowledge::open_working(knowledge.project_path())
}

//
// MARK: Opening
//

/// Program in an opened project, with the settings used to import and analyze it.
#[derive(Clone, Debug)]
pub struct ProjectProgram {
    /// Image identity of the program.
    pub image: String,

    /// Name shown for the program. It is the archive member name, or a distinct file name for a
    /// program that is not a member.
    pub name: String,

    /// Path to a file with the source bytes. The engine reads this file.
    ///
    /// The original file is used if it is unchanged, and an unpacked copy otherwise. The path is
    /// `None` for a program without a file.
    pub source: Option<PathBuf>,

    /// Import settings for a source without an executable header.
    pub raw: Option<RawImage>,

    /// Engine selector when this program is a static-library member.
    pub member: Option<String>,

    /// Options used to analyze the program, or `None` while it is only loaded.
    pub analysis: Option<kirin_core::analysis::AnalysisOptions>,

    /// If true, the program is labeled by hand and left unanalyzed on purpose.
    pub manual: bool,
}

impl ProjectProgram {
    /// Creates the entry for `program`, which was read from `source`, before any edit.
    ///
    /// The entry is named after the program. The program starts without a manual mark.
    pub fn new(program: &Program, source: Option<PathBuf>) -> Self {
        Self {
            image: program.image.clone(),
            name: program.name.clone(),
            source,
            raw: program.raw_image.clone(),
            member: program
                .member
                .as_ref()
                .map(|member| member.selector.clone()),
            analysis: program.analysis.clone(),
            manual: false,
        }
    }
}

/// Project file opened into a working copy, with its programs.
pub struct Opened {
    /// Knowledge of the project, read from its working copy.
    pub knowledge: Knowledge,

    /// Project programs in the order they were added.
    pub programs: Vec<ProjectProgram>,
}
/// Returns the image identities in a project file without opening a working copy.
///
/// # Errors
///
/// Returns a message if the file cannot be read or contains no program.
pub fn images_of(file: &Path) -> Result<Vec<String>, String> {
    let images: Vec<_> = Store::open(file)
        .and_then(|store| store.snapshot())
        .map_err(|e| store_error_text(&e))?
        .images
        .into_iter()
        .map(|image| image.id)
        .collect();
    if images.is_empty() {
        return Err(tr!("project-has-no-program"));
    }
    Ok(images)
}

/// Opens the project at `file` into a new working copy.
///
/// Every embedded source is located or unpacked and registered so that the engine and memory
/// regions can read it by identity.
///
/// # Errors
///
/// Returns a message if the file is not a Kirin project, contains no program, or a source cannot be
/// located. No working copy is left behind on failure.
pub fn open(file: &Path) -> Result<Opened, String> {
    open_in(&Directories::standard()?, file)
}

/// Opens a project like [`open`], placing its working copy and unpacked sources in `dirs`.
///
/// # Errors
///
/// Returns the same errors as [`open`].
pub fn open_in(dirs: &Directories, file: &Path) -> Result<Opened, String> {
    // The file is read in place first so that a damaged or foreign file is refused before anything
    // is copied.
    let snapshot = Store::open(file)
        .and_then(|store| store.snapshot())
        .map_err(|e| {
            tr!(
                "project-not-a-project",
                file = file.display().to_string(),
                error = store_error_text(&e)
            )
        })?;
    if snapshot.images.is_empty() {
        return Err(tr!("project-has-no-program"));
    }

    let members = members_of(&snapshot.extensions)?;
    let working = new_working_path(&dirs.working)?;
    std::fs::copy(file, &working).map_err(|e| tr!("project-unreadable", error = e.to_string()))?;
    let result = (|| {
        let knowledge = Knowledge::open_working(&working)?;
        let store = Store::open(&working).map_err(|e| store_error_text(&e))?;

        // Every embedded file is located, because programs and memory regions may read any of them.
        let mut located = std::collections::BTreeMap::new();

        for source in &snapshot.sources {
            let path = locate(&store, &snapshot.sources, &source.id, &dirs.unpacked)?;

            // Registration makes a PDB findable by its GUID and age, and a separate debug file by
            // its build ID or debug link CRC, wherever its program is read from.
            if source.name.to_ascii_lowercase().ends_with(".pdb") {
                kirin_analysis::debug_info::pdb::register(&path);
            } else if !snapshot
                .images
                .iter()
                .any(|image| image.primary_source.as_deref() == Some(source.id.as_str()))
            {
                kirin_analysis::debug_info::separate::register(&path);
            }
            located.insert(source.id.clone(), path);
        }
        let raws = raws_of(&snapshot.extensions)?;
        let analyses = analyses_of(&snapshot.extensions)?;

        // Files with the same name (e.g. `a.o` and `sub/a.o` in a thin archive) are told
        // apart by their folders.
        let files: Vec<_> = snapshot
            .images
            .iter()
            .filter(|image| !members.contains_key(&image.id))
            .collect();
        let file_names: std::collections::HashMap<&String, String> = files
            .iter()
            .map(|image| &image.id)
            .zip(distinct_names(
                &files
                    .iter()
                    .map(|image| Path::new(&image.original_path))
                    .collect::<Vec<_>>(),
            ))
            .collect();
        let programs = snapshot
            .images
            .iter()
            .map(|image| {
                let primary = image
                    .primary_source
                    .as_ref()
                    .ok_or_else(|| tr!("project-missing-file"))?;
                let member = members.get(&image.id).cloned();
                let name = member
                    .clone()
                    .or_else(|| file_names.get(&image.id).cloned())
                    .unwrap_or_else(|| tr!("project-program-name"));
                Ok(ProjectProgram {
                    image: image.id.clone(),
                    name,
                    source: Some(
                        located
                            .get(primary)
                            .cloned()
                            .ok_or_else(|| tr!("project-missing-file"))?,
                    ),
                    raw: raws.get(&image.id).cloned(),
                    analysis: analyses.images.get(&image.id).cloned(),
                    manual: analyses.manual.contains(&image.id),
                    member,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        Ok(Opened {
            knowledge,
            programs,
        })
    })();

    match &result {
        Ok(opened) => {
            log::info!(target: "kirin::project", "Opened {}", file.display());
            record_owner(
                &working,
                &Owner {
                    file: Some(file.to_owned()),
                    name: stem(file),
                    saved: opened.knowledge.revision(),
                },
            )
        }
        Err(error) => {
            log::warn!(target: "kirin::project", "Opening {} failed: {error}", file.display());
            release(&working);
            remove_working_files(&working);
        }
    }

    result
}

// Returns a path with the bytes of source `id` and registers that path.
//
// Registration lets the engine and memory regions read the file by its identity.
fn locate(
    store: &Store,
    sources: &[SourceFile],
    id: &str,
    unpacked: &Path,
) -> Result<PathBuf, String> {
    let path = find(store, sources, id, unpacked)?;
    kirin_analysis::source::register(id, &path);
    Ok(path)
}

// Returns the original file if it still has the bytes of `id`, or a copy unpacked from the project
// otherwise. An unpacked copy is reused while it still verifies.
fn find(
    store: &Store,
    sources: &[SourceFile],
    id: &str,
    unpacked: &Path,
) -> Result<PathBuf, String> {
    let cancel = kirin_analysis::Cancellation::default();
    let source = sources
        .iter()
        .find(|source| source.id == id)
        .ok_or_else(|| tr!("project-missing-file-of", id = id))?;
    let original = PathBuf::from(&source.original_path);
    if !source.original_path.is_empty()
        && original.is_file()
        && kirin_analysis::source::verify(&original, id, &cancel).is_ok()
    {
        return Ok(original);
    }
    let hash = id
        .strip_prefix("sha256:")
        .filter(|hash| hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(|| tr!("project-identity-invalid"))?;
    let directory = unpacked.join(hash);
    let unpacked = directory.join(&source.name);
    if unpacked.is_file() && kirin_analysis::source::verify(&unpacked, id, &cancel).is_ok() {
        return Ok(unpacked);
    }
    std::fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
    let partial = directory.join(format!(".{}.{}", source.name, std::process::id()));
    let written = (|| {
        let mut out = std::fs::File::create(&partial).map_err(|e| e.to_string())?;
        store
            .read_source(id, &mut out)
            .map_err(|e| store_error_text(&e))?;
        out.sync_all().map_err(|e| e.to_string())?;
        std::fs::rename(&partial, &unpacked).map_err(|e| e.to_string())
    })();
    if let Err(error) = written {
        let _ = std::fs::remove_file(&partial);
        return Err(tr!("project-file-not-unpacked", error = error));
    }
    kirin_analysis::source::verify(&unpacked, id, &cancel)
        .map_err(|e| tr!("project-file-damaged", error = error_text(&e)))?;
    Ok(unpacked)
}

//
// MARK: Region files
//

/// Returns the identity, name, and size of a file that memory regions may read.
///
/// The import forms call this before a project contains the file. The file is registered so that
/// the import can read it. The new project then embeds it.
///
/// # Errors
///
/// Returns a message if the file cannot be read or is empty.
pub fn identify(path: &Path) -> Result<SourceFile, String> {
    let file = kirin_analysis::source::open(path, &kirin_analysis::Cancellation::default())
        .map_err(|e| {
            tr!(
                "file-unreadable",
                file = path.display().to_string(),
                error = error_text(&e)
            )
        })?;
    if file.bytes.is_empty() {
        return Err(tr!("file-empty", file = path.display().to_string()));
    }
    kirin_analysis::source::register(&file.identity, path);
    Ok(SourceFile {
        id: file.identity,
        name: crate::text::file_name(path),
        original_path: path.to_string_lossy().into_owned(),
        size: file.bytes.len() as u64,
    })
}

/// Returns the file name of the source with content identity `id`.
///
/// Returns `None` if the file has not been chosen, imported, or unpacked in this session.
pub fn registered_name(id: &str) -> Option<String> {
    kirin_analysis::source::location(id).map(|path| crate::text::file_name(&path))
}

/// Embeds the file at `path` in the project so that memory regions can read it.
///
/// Adding a file that is already embedded changes nothing.
///
/// # Errors
///
/// Returns a message if the file cannot be read, is empty, or cannot be added.
pub fn add_source(knowledge: &Knowledge, path: &Path) -> Result<(Knowledge, SourceFile), String> {
    let cancel = kirin_analysis::Cancellation::default();
    let file = kirin_analysis::source::open(path, &cancel).map_err(|e| {
        tr!(
            "file-unreadable",
            file = path.display().to_string(),
            error = error_text(&e)
        )
    })?;
    if file.bytes.is_empty() {
        return Err(tr!("file-empty", file = path.display().to_string()));
    }

    let source = SourceFile {
        id: file.identity.clone(),
        name: crate::text::file_name(path),
        original_path: path.to_string_lossy().into_owned(),
        size: file.bytes.len() as u64,
    };

    if let Some(existing) = knowledge.sources().iter().find(|s| s.id == source.id) {
        kirin_analysis::source::register(&existing.id, path);
        return Ok((knowledge.clone(), existing.clone()));
    }

    let mut store = Store::open(knowledge.project_path()).map_err(|e| store_error_text(&e))?;
    store
        .add_source(knowledge.revision(), &source, &file.bytes)
        .map_err(|e| tr!("project-file-not-added", error = store_error_text(&e)))?;

    drop(store);
    kirin_analysis::source::register(&source.id, path);

    Ok((Knowledge::open_working(knowledge.project_path())?, source))
}

//
// MARK: Saving
//

/// Writes the project to `file`, replacing it atomically.
///
/// # Errors
///
/// Returns a message if the project cannot be saved.
pub fn save(knowledge: &Knowledge, file: &Path) -> Result<(), String> {
    Store::open(knowledge.project_path())
        .and_then(|store| store.save_to(file))
        .map_err(|e| {
            log::warn!(target: "kirin::project", "Saving {} failed: {e}", file.display());
            tr!("project-not-saved", error = store_error_text(&e))
        })?;
    log::info!(target: "kirin::project", "Saved {}", file.display());
    record_owner(
        knowledge.project_path(),
        &Owner {
            file: Some(file.to_owned()),
            name: stem(file),
            saved: knowledge.revision(),
        },
    );
    Ok(())
}

fn stem(file: &Path) -> String {
    file.file_stem()
        .map_or_else(String::new, |s| s.to_string_lossy().into_owned())
}

/// Returns `path` with the project extension appended, unless `path` already has it.
///
/// Any other extension is kept. For example, `analysis.txt` becomes `analysis.txt.kirin`.
pub fn with_extension(path: &Path) -> PathBuf {
    if path.extension().is_some_and(|ext| ext == EXTENSION) {
        path.to_owned()
    } else {
        let mut name = path.as_os_str().to_owned();
        name.push(".");
        name.push(EXTENSION);
        PathBuf::from(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::knowledge::Property;

    pub(super) struct Scratch(pub(super) PathBuf);
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    pub(super) fn scratch() -> Scratch {
        let path = std::env::temp_dir().join(format!("kirin-project-{}", crate::scratch::unique()));
        std::fs::create_dir_all(&path).unwrap();
        Scratch(path)
    }

    /// Returns the sample program as if it were imported from a file at `path`.
    pub(super) fn imported(path: &Path) -> Program {
        let bytes = b"\x7fELF pretend binary".to_vec();
        std::fs::write(path, &bytes).unwrap();
        let identity =
            kirin_analysis::source::identity(path, &kirin_analysis::Cancellation::default())
                .unwrap();
        let mut program = kirin_core::program::sample();
        program.image = identity;
        program
    }

    #[test]
    fn a_program_labelled_by_hand_stays_so_until_analyzed() {
        let dir = scratch();
        let dirs = Directories {
            working: dir.0.join("state/kirin/working"),
            unpacked: dir.0.join("cache/kirin/sources"),
        };
        let binary = dir.0.join("tool");
        let mut program = imported(&binary);
        program.analysis = None;
        let created = create_in(&dirs, &program, Some(&binary)).unwrap();
        let manual = set_manual(&created, &program.image, true).unwrap();
        let file = dir.0.join("manual.kirin");
        save(&manual, &file).unwrap();
        discard(&manual);
        let opened = open_in(&dirs, &file).unwrap();
        assert!(opened.programs[0].manual);
        assert!(opened.programs[0].analysis.is_none());

        // Analyzing the image clears the manual mark.
        program.analysis = Some(Default::default());
        let analyzed = record_analysis(&opened.knowledge, &program).unwrap();
        save(&analyzed, &file).unwrap();
        discard(&analyzed);
        let again = open_in(&dirs, &file).unwrap();
        assert!(!again.programs[0].manual);
        assert!(again.programs[0].analysis.is_some());
        discard(&again.knowledge);
    }

    #[test]
    fn projects_save_reopen_and_find_or_unpack_their_source() {
        let dir = scratch();
        let dirs = Directories {
            working: dir.0.join("state/kirin/working"),
            unpacked: dir.0.join("cache/kirin/sources"),
        };
        let binary = dir.0.join("tool");
        let program = imported(&binary);
        let created = create_in(&dirs, &program, Some(&binary)).unwrap();
        let working = created.project_path().to_owned();
        assert!(working.starts_with(dir.0.join("state/kirin/working")));

        // The extension write is part of creation, not a user edit.
        assert!(created.revision() <= 1);
        let start = created.revision();
        let location = program.location(0x1000);
        let named = created
            .edit(
                start,
                &program,
                location.clone(),
                Property::Name,
                "start".into(),
            )
            .unwrap();
        let file = with_extension(&dir.0.join("analysis"));
        assert_eq!(file.extension().unwrap(), "kirin");
        save(&named, &file).unwrap();
        discard(&named);
        assert!(!working.exists());

        // The project is reopened while the original binary is unchanged, so the binary is used.
        let opened = open_in(&dirs, &file).unwrap();
        assert_eq!(opened.programs[0].image, program.image);
        assert_eq!(opened.programs[0].source.as_ref(), Some(&binary));
        assert!(opened.programs[0].raw.is_none());
        assert_eq!(
            opened.knowledge.value(&location, Property::Name),
            Some("start")
        );
        assert_ne!(opened.knowledge.project_path(), working);

        // Edits go to the working copy, not the project file.
        let later = opened
            .knowledge
            .edit(
                named.revision(),
                &program,
                location.clone(),
                Property::Comment,
                "note".into(),
            )
            .unwrap();

        assert_eq!(
            Store::open(&file).unwrap().revision().unwrap(),
            named.revision()
        );

        discard(&later);

        // The original is gone, so the embedded bytes are unpacked instead.
        std::fs::remove_file(&binary).unwrap();
        let moved = open_in(&dirs, &file).unwrap();
        assert!(
            moved.programs[0]
                .source
                .as_ref()
                .unwrap()
                .starts_with(dir.0.join("cache/kirin/sources"))
        );
        assert_eq!(
            std::fs::read(moved.programs[0].source.as_ref().unwrap()).unwrap(),
            b"\x7fELF pretend binary"
        );

        discard(&moved.knowledge);

        // A changed original is not trusted either.
        std::fs::write(&binary, b"different").unwrap();
        let changed = open_in(&dirs, &file).unwrap();
        assert_ne!(changed.programs[0].source.as_ref(), Some(&binary));
        discard(&changed.knowledge);

        // A file that is not a project is refused, and no working copy is left behind.
        let bogus = dir.0.join("bogus.kirin");
        std::fs::write(&bogus, b"not sqlite").unwrap();
        assert!(open_in(&dirs, &bogus).is_err());
        let left = std::fs::read_dir(dir.0.join("state/kirin/working"))
            .unwrap()
            .count();
        assert_eq!(left, 0);
    }

    #[test]
    fn regions_read_other_files_embedded_in_the_project() {
        use crate::memory::layout::{Backing, Layout};
        let dir = scratch();
        let dirs = Directories {
            working: dir.0.join("state"),
            unpacked: dir.0.join("unpacked"),
        };
        let binary = dir.0.join("tool");
        let program = imported(&binary);
        let rom = dir.0.join("rom.bin");
        std::fs::write(&rom, b"ROM-CONTENTS").unwrap();
        let created = create_in(&dirs, &program, Some(&binary)).unwrap();
        let (added, file) = add_source(&created, &rom).unwrap();

        assert!(
            added.revision() > created.revision(),
            "adding a file is a change"
        );
        assert_eq!(file.name, "rom.bin");
        assert_eq!(
            distinct_names(&[
                Path::new("/lib/a.o"),
                Path::new("/lib/sub/a.o"),
                Path::new("/lib/b.o"),
            ]),
            // The parts are joined with the platform separator, as tabs show them.
            [
                &format!("lib{}a.o", std::path::MAIN_SEPARATOR),
                &format!("sub{}a.o", std::path::MAIN_SEPARATOR),
                "b.o"
            ]
        );
        assert_eq!(
            distinct_names(&[Path::new("/a"), Path::new("/a")]),
            vec![format!("{}a", std::path::MAIN_SEPARATOR); 2]
        );
        assert_eq!(added.sources().len(), 2);

        // Adding it again changes nothing.
        let (again, same) = add_source(&added, &rom).unwrap();
        assert_eq!(
            (again.revision(), same.id.clone()),
            (added.revision(), file.id.clone())
        );

        // A region backed by the second file reads its bytes.
        let mut layout = Layout::from_program(&program);
        let block = &mut layout.blocks[0];
        block.length = block.length.max(4);
        block.backing = Backing::File {
            source: Some(file.id.clone()),
            offset: 4,
            initialized: 4,
        };

        let edited = added
            .edit_memory_layout(
                added.revision(),
                &program,
                Some(&binary),
                Some(layout.clone()),
            )
            .unwrap();
        let mapped = layout.apply(&program, Some(&binary)).unwrap();
        let memory = &mapped.memory[0];
        assert_eq!(memory.bytes.as_ref(), b"CONT");
        assert_eq!(memory.source.as_deref(), Some(file.id.as_str()));

        // A round trip through the editor model leaves the layout unchanged.
        assert_eq!(
            Layout::from_program(&mapped).blocks[0].backing,
            layout.blocks[0].backing
        );

        // When the project is reopened without the original, the embedded copy is unpacked.
        let saved = dir.0.join("fw.kirin");
        save(&edited, &saved).unwrap();
        discard(&edited);
        std::fs::remove_file(&rom).unwrap();
        let opened = open_in(&dirs, &saved).unwrap();
        let location = kirin_analysis::source::location(&file.id).unwrap();
        assert!(location.starts_with(&dirs.unpacked));
        assert_eq!(std::fs::read(&location).unwrap(), b"ROM-CONTENTS");
        let layout = opened.knowledge.memory_layout(&program).unwrap().unwrap();
        let mapped = layout.apply(&program, Some(&binary)).unwrap();
        assert_eq!(mapped.memory[0].bytes.as_ref(), b"CONT");
        discard(&opened.knowledge);
        assert!(add_source(&opened.knowledge, &dir.0.join("missing")).is_err());
    }

    #[test]
    fn a_project_keeps_each_added_programs_own_import_settings() {
        let dir = scratch();
        let dirs = Directories {
            working: dir.0.join("state/kirin/working"),
            unpacked: dir.0.join("cache/kirin/sources"),
        };
        let first_path = dir.0.join("tool");
        let first = imported(&first_path);
        let created = create_in(&dirs, &first, Some(&first_path)).unwrap();
        let raw_path = dir.0.join("firmware.bin");
        let mut raw = imported(&raw_path);
        let settings = RawImage::whole_file("x86:LE:64:default", &raw.image, 0x8000, 0x10);

        raw.image = format!("raw:{}", raw.image);
        raw.raw_image = Some(settings.clone());
        let added = add_program(&created, &raw, &raw_path).unwrap();
        assert!(added.revision() > created.revision());
        let file = with_extension(&dir.0.join("mixed"));
        save(&added, &file).unwrap();
        discard(&added);
        let opened = open_in(&dirs, &file).unwrap();
        let programs: Vec<_> = opened
            .programs
            .iter()
            .map(|p| (p.image.clone(), p.raw.clone()))
            .collect();

        assert_eq!(
            programs,
            [
                (first.image.clone(), None),
                (raw.image.clone(), Some(settings))
            ]
        );

        discard(&opened.knowledge);
    }

    #[test]
    fn removing_a_program_drops_its_record_and_guards_the_last_one() {
        let dir = scratch();
        let dirs = Directories {
            working: dir.0.join("state/kirin/working"),
            unpacked: dir.0.join("cache/kirin/sources"),
        };
        let first_path = dir.0.join("tool");
        let first = imported(&first_path);
        let created = create_in(&dirs, &first, Some(&first_path)).unwrap();
        assert!(remove_program(&created, &first.image).is_err());

        let second_path = dir.0.join("helper.bin");
        let mut second = imported(&second_path);
        let settings = RawImage::whole_file("x86:LE:64:default", &second.image, 0x8000, 0x10);
        second.image = format!("raw:{}", second.image);
        second.raw_image = Some(settings);
        let added = add_program(&created, &second, &second_path).unwrap();
        assert_eq!(added.images().len(), 2);

        let removed = remove_program(&added, &second.image).unwrap();
        assert_eq!(removed.images().len(), 1);
        assert_eq!(removed.images()[0].id, first.image);

        let file = with_extension(&dir.0.join("trimmed"));
        save(&removed, &file).unwrap();
        discard(&removed);
        let opened = open_in(&dirs, &file).unwrap();
        assert_eq!(opened.programs.len(), 1);
        assert_eq!(opened.programs[0].image, first.image);
        discard(&opened.knowledge);
    }
}
