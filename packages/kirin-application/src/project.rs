//! Projects: one `.kirin` file per analysis, holding the user's knowledge and
//! the bytes of every file that backs its memory.
//!
//! An open project edits a private working copy, so every edit is durable at
//! once (and undo history with it) while the project file changes only on
//! Save. Closing a project, saved or not, deletes its working copy.
//!
//! While a working copy is open its process holds a lock on `COPY.lock`,
//! and `COPY.json` says which project file it belongs to and which
//! revision that file holds ([`Owner`]). A copy nobody holds is left from a
//! Kirin that stopped without closing it: [`orphans`] lists those with
//! changes the file lacks, for the user to recover ([`recover`]) or discard.
use crate::knowledge::Knowledge;
use kirin_domain::{program::Program, raw_image::RawImage};
use kirin_project::{ImageIdentity, SourceFile, Store};
use std::path::{Path, PathBuf};

/// The file extension of project files.
pub const EXTENSION: &str = "kirin";

/// Whether `path` is a project file, judged by its SQLite header and
/// application id rather than its name.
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

/// Where an open project's working copies live.
pub fn working_directory() -> Result<PathBuf, String> {
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state")))
        .ok_or("No state directory is configured")?;
    Ok(base.join("kirin/working"))
}

/// Embedded sources unpacked for the engine, which reads files by path.
pub fn unpacked_directory() -> PathBuf {
    std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))
        .unwrap_or_else(std::env::temp_dir)
        .join("kirin/sources")
}

/// Where working copies and unpacked sources go.
#[derive(Clone, Debug)]
pub struct Directories {
    pub working: PathBuf,
    pub unpacked: PathBuf,
}
impl Directories {
    pub fn standard() -> Result<Self, String> {
        Ok(Self {
            working: working_directory()?,
            unpacked: unpacked_directory(),
        })
    }
}

/// What a working copy belongs to, kept beside it as `COPY.json`.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Owner {
    /// The project file; `None` while untitled.
    pub file: Option<PathBuf>,
    /// The project's name, for the recovery prompt.
    pub name: String,
    /// The revision the project file holds (or the copy started at).
    pub saved: u64,
}

fn sidecar(working: &Path, extension: &str) -> PathBuf {
    let mut path = working.as_os_str().to_owned();
    path.push(".");
    path.push(extension);
    PathBuf::from(path)
}

/// Locks held on working copies this process has open, by copy.
static LOCKS: std::sync::Mutex<Option<std::collections::HashMap<PathBuf, std::fs::File>>> =
    std::sync::Mutex::new(None);

/// Takes the lock on `working`; false when another process holds it.
fn claim(working: &Path) -> bool {
    let Ok(lock) = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(sidecar(working, "lock"))
    else {
        // Without a lock file the copy can still be used; it is just not
        // protected from a second Kirin's recovery prompt.
        return true;
    };
    if lock.try_lock().is_err() {
        return false;
    }
    LOCKS
        .lock()
        .unwrap()
        .get_or_insert_with(Default::default)
        .insert(working.to_owned(), lock);
    true
}

fn release(working: &Path) {
    if let Some(locks) = LOCKS.lock().unwrap().as_mut() {
        locks.remove(working);
    }
}

/// Records what the working copy at `working` belongs to.
fn record_owner(working: &Path, owner: &Owner) {
    if let Ok(text) = serde_json::to_vec_pretty(owner) {
        let path = sidecar(working, "json");
        let partial = sidecar(working, "json.partial");
        if std::fs::write(&partial, text).is_ok() {
            let _ = std::fs::rename(&partial, &path);
        }
    }
}

fn read_owner(working: &Path) -> Option<Owner> {
    serde_json::from_slice(&std::fs::read(sidecar(working, "json")).ok()?).ok()
}

/// A fresh, unique working-copy path, locked by this process.
fn new_working_path(directory: &Path) -> Result<PathBuf, String> {
    let path = unique_working_path(directory)?;
    claim(&path);
    Ok(path)
}

fn unique_working_path(directory: &Path) -> Result<PathBuf, String> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    std::fs::create_dir_all(directory).map_err(|e| e.to_string())?;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let next = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    Ok(directory.join(format!(
        "{}-{nanos:x}-{next}.{EXTENSION}",
        std::process::id()
    )))
}

/// Names for several files, as VS Code names editors: each its file name,
/// with as many parent directories as tell apart files of the same name
/// (`a.o` and `sub/a.o`).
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

/// The display name of a file: its name without directories.
fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

fn image_identity(program: &Program, source: Option<&Path>) -> ImageIdentity {
    let primary = program.source_identity();
    ImageIdentity {
        id: program.image.clone(),
        original_path: source
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default(),
        sha256: primary.strip_prefix("sha256:").unwrap_or("").into(),
        processor: program.architecture.clone(),
        processor_version: kirin_kuna::TESTED_VERSION.into(),
        abi: "unknown".into(),
        primary_source: primary.starts_with("sha256:").then(|| primary.to_owned()),
    }
}

/// A new untitled project for a program just imported from `source`, with
/// the source's bytes embedded. Without a source (the built-in sample) it
/// embeds nothing.
pub fn create(program: &Program, source: Option<&Path>) -> Result<Knowledge, String> {
    create_in(&Directories::standard()?, program, source)
}
pub fn create_in(
    dirs: &Directories,
    program: &Program,
    source: Option<&Path>,
) -> Result<Knowledge, String> {
    let cancel = kirin_kuna::Cancellation::default();
    let file = source
        .map(|source| {
            kirin_kuna::source::verified(source, program.source_identity(), &cancel)
                .map_err(|e| format!("The imported file changed: {e}"))
                .map(|file| (source, file))
        })
        .transpose()?;
    let embedded = file.as_ref().map(|(path, file)| {
        (
            SourceFile {
                id: file.identity.clone(),
                name: file_name(path),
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
        .map_err(|e| format!("The project could not be created: {e}"))?;
    if let Some(raw) = &program.raw_image {
        let raws = std::collections::BTreeMap::from([(program.image.clone(), raw.clone())]);
        store
            .set_extension(0, RAW_IMPORT, &raw_data(&raws))
            .map_err(|e| e.to_string())?;
    }
    if let Some(options) = &program.analysis {
        let analyses = Analyses {
            images: std::collections::BTreeMap::from([(program.image.clone(), options.clone())]),
            manual: Default::default(),
        };
        store
            .set_extension(
                store.revision().map_err(|e| e.to_string())?,
                ANALYSIS,
                &analysis_data(&analyses),
            )
            .map_err(|e| e.to_string())?;
    }
    if let Some(member) = &program.member {
        let members =
            std::collections::BTreeMap::from([(program.image.clone(), member.selector.clone())]);
        store
            .set_extension(
                store.revision().map_err(|e| e.to_string())?,
                MEMBERS,
                &members_data(&members),
            )
            .map_err(|e| e.to_string())?;
    }
    drop(store);
    if let Some((path, file)) = &file {
        kirin_kuna::source::register(&file.identity, path);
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

/// Extension holding each raw import's interpretation of its source, by
/// image: `{"images": {image: settings}}`.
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
        Some(data) if data.schema != RAW_IMPORT_SCHEMA => Err(
            "This project was saved by an older version of Kirin. Import the binary again.".into(),
        ),
        Some(data) => serde_json::from_value(data.value["images"].clone())
            .map_err(|e| format!("The project's import settings are invalid: {e}")),
        None => Ok(Default::default()),
    }
}

/// Other files a program needs: those a raw import's regions read, chosen
/// in the import wizard, and the separate debug files its debug info was
/// read from (a PDB; a split DWARF file and its dwz supplementary file).
fn other_files(
    program: &Program,
    cancel: &kirin_kuna::Cancellation,
) -> Result<Vec<(SourceFile, kirin_domain::bytes::Bytes)>, String> {
    program
        .raw_image
        .iter()
        .flat_map(|raw| raw.other_sources())
        .chain(program.debug.files.iter().map(String::as_str))
        .map(|id| {
            let path = kirin_kuna::source::location(id)
                .ok_or_else(|| format!("A region reads a file that is unavailable ({id})"))?;
            let file = kirin_kuna::source::verified(&path, id, cancel)
                .map_err(|e| format!("{} changed: {e}", path.display()))?;
            Ok((
                SourceFile {
                    id: id.to_owned(),
                    name: file_name(&path),
                    original_path: path.to_string_lossy().into_owned(),
                    size: file.bytes.len() as u64,
                },
                file.bytes,
            ))
        })
        .collect()
}
/// Extension naming the static-library member each of the project's
/// programs is, by image: `{"members": {image: selector}}`.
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
            .map_err(|e| format!("The project's archive members are invalid: {e}")),
        None => Ok(Default::default()),
    }
}

/// Extension holding how each program was analyzed, by image:
/// `{"images": {image: options}, "manual": [image]}`. A program `images`
/// does not list is only loaded, and opens so until the user analyzes it;
/// one in `manual` is labelled by hand, so it does not ask to be analyzed.
const ANALYSIS: &str = "kirin.analysis";

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Analyses {
    #[serde(default)]
    images: std::collections::BTreeMap<String, kirin_domain::analysis::AnalysisOptions>,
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
            .map_err(|e| format!("The project's analysis options are invalid: {e}")),
        None => Ok(Default::default()),
    }
}

/// Records that `image` is labelled by hand (or, `manual` false, no longer):
/// it opens unanalyzed without asking to be analyzed.
pub fn set_manual(knowledge: &Knowledge, image: &str, manual: bool) -> Result<Knowledge, String> {
    let mut store = Store::open(knowledge.project_path()).map_err(|e| e.to_string())?;
    let snapshot = store.snapshot().map_err(|e| e.to_string())?;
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
        .map_err(|e| e.to_string())?;
    drop(store);
    Knowledge::open_working(knowledge.project_path())
}

/// Records that `program` was analyzed (with `program.analysis`), and
/// embeds the files its analysis read that the project lacks: the PDB its
/// debug info came from.
pub fn record_analysis(knowledge: &Knowledge, program: &Program) -> Result<Knowledge, String> {
    let Some(options) = &program.analysis else {
        return Ok(knowledge.clone());
    };
    let cancel = kirin_kuna::Cancellation::default();
    let mut store = Store::open(knowledge.project_path()).map_err(|e| e.to_string())?;
    let snapshot = store.snapshot().map_err(|e| e.to_string())?;
    let mut analyses = analyses_of(&snapshot.extensions)?;
    // Analyzed, it is no longer labelled by hand.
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
        revision = store
            .add_source(revision, file, bytes)
            .map_err(|e| format!("A file the analysis read could not be added: {e}"))?;
    }
    if !unchanged {
        analyses
            .images
            .insert(program.image.clone(), options.clone());
        analyses.manual.remove(&program.image);
        store
            .set_extension(revision, ANALYSIS, &analysis_data(&analyses))
            .map_err(|e| e.to_string())?;
    }
    drop(store);
    Knowledge::open_working(knowledge.project_path())
}

/// Adds a program just imported from `source` to an open project: another
/// member of a static library, or any other file. Its source (and the files
/// a raw import's regions read) are embedded unless the project holds them.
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
    let cancel = kirin_kuna::Cancellation::default();
    let file = kirin_kuna::source::verified(source, program.source_identity(), &cancel)
        .map_err(|e| format!("The imported file changed: {e}"))?;
    let embedded = SourceFile {
        id: file.identity.clone(),
        name: file_name(source),
        original_path: source.to_string_lossy().into_owned(),
        size: file.bytes.len() as u64,
    };
    let others = other_files(program, &cancel)?;
    let mut store = Store::open(knowledge.project_path()).map_err(|e| e.to_string())?;
    let snapshot = store.snapshot().map_err(|e| e.to_string())?;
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
        .map_err(|e| format!("The program could not be added to the project: {e}"))?;
    drop(store);
    kirin_kuna::source::register(&file.identity, source);
    Knowledge::open_working(knowledge.project_path())
}

/// One program of an opened project.
#[derive(Clone, Debug)]
pub struct ProjectProgram {
    pub image: String,
    /// What to call it: its member name, else its file's name.
    pub name: String,
    /// A path holding its source's bytes for the engine: the original file
    /// when it is unchanged, else an unpacked copy.
    pub source: PathBuf,
    /// How to interpret the source when it has no executable header.
    pub raw: Option<RawImage>,
    /// The static-library member it is, by the engine's selector.
    pub member: Option<String>,
    /// How it was analyzed; `None` while it is only loaded.
    pub analysis: Option<kirin_domain::analysis::AnalysisOptions>,
    /// Labelled by hand: left unanalyzed on purpose.
    pub manual: bool,
}

/// A project file opened into a working copy, ready to be analyzed.
pub struct Opened {
    pub knowledge: Knowledge,
    /// Its programs, in the order they were added.
    pub programs: Vec<ProjectProgram>,
}

/// The programs a project file describes, read without opening it.
pub fn images_of(file: &Path) -> Result<Vec<String>, String> {
    let images: Vec<_> = Store::open(file)
        .and_then(|store| store.snapshot())
        .map_err(|e| e.to_string())?
        .images
        .into_iter()
        .map(|image| image.id)
        .collect();
    if images.is_empty() {
        return Err("The project describes no program".into());
    }
    Ok(images)
}

/// Opens the project at `file` into a new working copy.
pub fn open(file: &Path) -> Result<Opened, String> {
    open_in(&Directories::standard()?, file)
}
pub fn open_in(dirs: &Directories, file: &Path) -> Result<Opened, String> {
    // Read the file in place first: a damaged or foreign file is refused
    // before anything is copied.
    let snapshot = Store::open(file)
        .and_then(|store| store.snapshot())
        .map_err(|e| format!("{} is not a Kirin project: {e}", file.display()))?;
    if snapshot.images.is_empty() {
        return Err("The project describes no program".into());
    }
    let members = members_of(&snapshot.extensions)?;
    let working = new_working_path(&dirs.working)?;
    std::fs::copy(file, &working).map_err(|e| format!("The project could not be read: {e}"))?;
    let result = (|| {
        let knowledge = Knowledge::open_working(&working)?;
        let store = Store::open(&working).map_err(|e| e.to_string())?;
        // Every embedded file: programs and memory regions may read any.
        let mut located = std::collections::BTreeMap::new();
        for source in &snapshot.sources {
            let path = locate(&store, &snapshot.sources, &source.id, &dirs.unpacked)?;
            // A PDB is found by the GUID its program names, a separate
            // debug file by its build ID, wherever they are.
            if source.name.to_ascii_lowercase().ends_with(".pdb") {
                crate::types::pdb::register(&path);
            } else if !snapshot
                .images
                .iter()
                .any(|image| image.primary_source.as_deref() == Some(source.id.as_str()))
            {
                crate::types::separate::register(&path);
            }
            located.insert(source.id.clone(), path);
        }
        let raws = raws_of(&snapshot.extensions)?;
        let analyses = analyses_of(&snapshot.extensions)?;
        // Files of one name (a thin archive's `a.o` and `sub/a.o`) are told
        // apart by their directories.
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
                    .ok_or("The project has no embedded source file")?;
                let member = members.get(&image.id).cloned();
                let name = member
                    .clone()
                    .or_else(|| file_names.get(&image.id).cloned())
                    .unwrap_or_else(|| "program".into());
                Ok(ProjectProgram {
                    image: image.id.clone(),
                    name,
                    source: located
                        .get(primary)
                        .cloned()
                        .ok_or("The project is missing a program's source")?,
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

/// A path with `id`'s bytes: the original file if it still holds them, else
/// a copy unpacked from the project (reused while it verifies). Registered,
/// so the engine and memory regions can read the file by its identity.
fn locate(
    store: &Store,
    sources: &[SourceFile],
    id: &str,
    unpacked: &Path,
) -> Result<PathBuf, String> {
    let path = find(store, sources, id, unpacked)?;
    kirin_kuna::source::register(id, &path);
    Ok(path)
}
fn find(
    store: &Store,
    sources: &[SourceFile],
    id: &str,
    unpacked: &Path,
) -> Result<PathBuf, String> {
    let cancel = kirin_kuna::Cancellation::default();
    let source = sources
        .iter()
        .find(|source| source.id == id)
        .ok_or_else(|| format!("The project is missing its source {id}"))?;
    let original = PathBuf::from(&source.original_path);
    if !source.original_path.is_empty()
        && original.is_file()
        && kirin_kuna::source::verify(&original, id, &cancel).is_ok()
    {
        return Ok(original);
    }
    let hash = id
        .strip_prefix("sha256:")
        .filter(|hash| hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or("The project's source identity is invalid")?;
    let directory = unpacked.join(hash);
    let unpacked = directory.join(&source.name);
    if unpacked.is_file() && kirin_kuna::source::verify(&unpacked, id, &cancel).is_ok() {
        return Ok(unpacked);
    }
    std::fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
    let partial = directory.join(format!(".{}.{}", source.name, std::process::id()));
    let written = (|| {
        let mut out = std::fs::File::create(&partial).map_err(|e| e.to_string())?;
        store.read_source(id, &mut out).map_err(|e| e.to_string())?;
        out.sync_all().map_err(|e| e.to_string())?;
        std::fs::rename(&partial, &unpacked).map_err(|e| e.to_string())
    })();
    if let Err(error) = written {
        let _ = std::fs::remove_file(&partial);
        return Err(format!(
            "The project's source could not be unpacked: {error}"
        ));
    }
    kirin_kuna::source::verify(&unpacked, id, &cancel)
        .map_err(|e| format!("The project's embedded source is damaged: {e}"))?;
    Ok(unpacked)
}

/// Identifies a file regions may read before a project holds it (the raw
/// import wizard): its content identity, name and length. Registered, so the
/// import can read it and the new project embeds it.
pub fn identify(path: &Path) -> Result<SourceFile, String> {
    let file = kirin_kuna::source::open(path, &kirin_kuna::Cancellation::default())
        .map_err(|e| format!("{} could not be read: {e}", path.display()))?;
    if file.bytes.is_empty() {
        return Err(format!("{} is empty", path.display()));
    }
    kirin_kuna::source::register(&file.identity, path);
    Ok(SourceFile {
        id: file.identity,
        name: file_name(path),
        original_path: path.to_string_lossy().into_owned(),
        size: file.bytes.len() as u64,
    })
}

/// Embeds the file at `path` in the project, so memory regions can read it.
/// Adding a file already embedded changes nothing.
pub fn add_source(knowledge: &Knowledge, path: &Path) -> Result<(Knowledge, SourceFile), String> {
    let cancel = kirin_kuna::Cancellation::default();
    let file = kirin_kuna::source::open(path, &cancel)
        .map_err(|e| format!("{} could not be read: {e}", path.display()))?;
    if file.bytes.is_empty() {
        return Err(format!("{} is empty", path.display()));
    }
    let source = SourceFile {
        id: file.identity.clone(),
        name: file_name(path),
        original_path: path.to_string_lossy().into_owned(),
        size: file.bytes.len() as u64,
    };
    if let Some(existing) = knowledge.sources().iter().find(|s| s.id == source.id) {
        kirin_kuna::source::register(&existing.id, path);
        return Ok((knowledge.clone(), existing.clone()));
    }
    let mut store = Store::open(knowledge.project_path()).map_err(|e| e.to_string())?;
    store
        .add_source(knowledge.revision(), &source, &file.bytes)
        .map_err(|e| format!("The file could not be added: {e}"))?;
    drop(store);
    kirin_kuna::source::register(&source.id, path);
    Ok((Knowledge::open_working(knowledge.project_path())?, source))
}

/// Writes the project to `file`, replacing it atomically.
pub fn save(knowledge: &Knowledge, file: &Path) -> Result<(), String> {
    Store::open(knowledge.project_path())
        .and_then(|store| store.save_to(file))
        .map_err(|e| {
            log::warn!(target: "kirin::project", "Saving {} failed: {e}", file.display());
            format!("The project could not be saved: {e}")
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

/// A working copy left by a Kirin that stopped without closing its
/// project, holding changes its project file lacks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Orphan {
    pub working: PathBuf,
    /// The project file; `None` for an untitled project.
    pub file: Option<PathBuf>,
    pub name: String,
    /// The revision the project file holds.
    pub saved: u64,
    /// When the copy last changed.
    pub changed: std::time::SystemTime,
}

/// Working copies no running Kirin holds, with changes to recover, newest
/// first. Those with nothing unsaved are removed. Each one listed stays
/// locked by this process until it is recovered or discarded, so a second
/// Kirin does not offer it too.
pub fn orphans() -> Vec<Orphan> {
    working_directory().map_or_else(|_| Vec::new(), |dir| orphans_in(&dir))
}

pub fn orphans_in(directory: &Path) -> Vec<Orphan> {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for path in entries.flatten().map(|entry| entry.path()) {
        if path.extension().is_none_or(|ext| ext != EXTENSION) {
            continue;
        }
        let held = LOCKS
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|locks| locks.contains_key(&path));
        if held || !claim(&path) {
            continue;
        }
        let Ok(store) = Store::open(&path) else {
            // Unreadable: nothing can be recovered from it.
            log::warn!(target: "kirin::project", "Removing unreadable working copy {}", path.display());
            discard_orphan(&path);
            continue;
        };
        let revision = store.revision().unwrap_or(u64::MAX);
        let owner = read_owner(&path).unwrap_or_else(|| Owner {
            file: None,
            name: store
                .sources()
                .ok()
                .and_then(|sources| sources.first().map(|s| s.name.clone()))
                .unwrap_or_else(|| "Untitled".into()),
            saved: 0,
        });
        drop(store);
        if revision == owner.saved {
            discard_orphan(&path);
            continue;
        }
        let changed = std::fs::metadata(&path)
            .and_then(|m| m.modified())
            .unwrap_or(std::time::UNIX_EPOCH);
        found.push(Orphan {
            working: path,
            file: owner.file,
            name: owner.name,
            saved: owner.saved,
            changed,
        });
    }
    found.sort_by_key(|orphan| std::cmp::Reverse(orphan.changed));
    found
}

/// Deletes a left working copy and its lock and owner files.
pub fn discard_orphan(working: &Path) {
    release(working);
    remove_working_files(working);
}

fn remove_working_files(working: &Path) {
    let _ = std::fs::remove_file(working);
    for extension in ["journal", "json", "lock"] {
        let _ = std::fs::remove_file(sidecar(working, extension));
    }
    let mut journal = working.as_os_str().to_owned();
    journal.push("-journal");
    let _ = std::fs::remove_file(journal);
}

/// Opens the left working copy `orphan` as its project, with the changes
/// its file lacks still unsaved, and deletes the left copy.
pub fn recover(orphan: &Orphan) -> Result<Opened, String> {
    recover_in(&Directories::standard()?, orphan)
}

pub fn recover_in(dirs: &Directories, orphan: &Orphan) -> Result<Opened, String> {
    let opened = open_in(dirs, &orphan.working)?;
    record_owner(
        opened.knowledge.project_path(),
        &Owner {
            file: orphan.file.clone(),
            name: orphan.name.clone(),
            saved: orphan.saved,
        },
    );
    discard_orphan(&orphan.working);
    log::info!(target: "kirin::project", "Recovered unsaved changes of {}", orphan.name);
    Ok(opened)
}

/// Deletes a project's working copy, once its project is closed. Only
/// files named like working copies are removed.
pub fn discard(knowledge: &Knowledge) {
    let path = knowledge.project_path();
    let working = path
        .parent()
        .is_some_and(|dir| dir.ends_with("kirin/working") || dir.ends_with("working"));
    if working && path.extension().is_some_and(|ext| ext == EXTENSION) {
        log::info!(target: "kirin::project", "Closed working copy {}", path.display());
        release(path);
        remove_working_files(path);
    }
}

/// `path` with the project extension, as a save dialog may omit it.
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

    struct Scratch(PathBuf);
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn scratch() -> Scratch {
        let path = std::env::temp_dir().join(format!(
            "kirin-project-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&path).unwrap();
        Scratch(path)
    }

    /// The sample program, presented as if imported from a file at `path`.
    fn imported(path: &Path) -> Program {
        let bytes = b"\x7fELF pretend binary".to_vec();
        std::fs::write(path, &bytes).unwrap();
        let identity =
            kirin_kuna::source::identity(path, &kirin_kuna::Cancellation::default()).unwrap();
        let mut program = kirin_domain::program::sample();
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
        // Analyzing it ends that.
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
    fn working_copies_left_behind_are_recovered_with_their_changes() {
        let dir = scratch();
        let dirs = Directories {
            working: dir.0.join("state/kirin/working"),
            unpacked: dir.0.join("cache/kirin/sources"),
        };
        let binary = dir.0.join("tool");
        let program = imported(&binary);
        let location = program.location(0x1000);
        let created = create_in(&dirs, &program, Some(&binary)).unwrap();
        let file = dir.0.join("saved.kirin");
        save(&created, &file).unwrap();
        let named = created
            .edit(
                created.revision(),
                &program,
                location.clone(),
                Property::Name,
                "start".into(),
            )
            .unwrap();
        // Another copy, saved and unchanged since.
        let clean = open_in(&dirs, &file).unwrap();
        let clean_path = clean.knowledge.project_path().to_owned();
        // Open copies are someone's: not offered.
        assert!(orphans_in(&dirs.working).is_empty());

        // Kirin stops without closing either.
        let left = named.project_path().to_owned();
        release(&left);
        release(&clean_path);
        // A copy another process holds is not offered either.
        let held = std::fs::OpenOptions::new()
            .write(true)
            .open(sidecar(&clean_path, "lock"))
            .unwrap();
        held.lock().unwrap();
        let found = orphans_in(&dirs.working);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].working, left);
        assert_eq!(found[0].file.as_deref(), Some(file.as_path()));
        assert_eq!(found[0].saved, created.revision());
        drop(held);
        // Unchanged since its save: removed quietly.
        release(&left);
        let again = orphans_in(&dirs.working);
        assert_eq!(again.len(), 1);
        assert!(!clean_path.exists());

        let recovered = recover_in(&dirs, &again[0]).unwrap();
        assert!(!left.exists(), "the left copy is gone");
        assert_eq!(
            recovered.knowledge.value(&location, Property::Name),
            Some("start")
        );
        assert_eq!(recovered.knowledge.revision(), named.revision());
        let owner = read_owner(recovered.knowledge.project_path()).unwrap();
        assert_eq!(owner.file.as_deref(), Some(file.as_path()));
        assert_eq!(owner.saved, created.revision());
        // The file itself still lacks the change until saved.
        let reopened = open_in(&dirs, &file).unwrap();
        assert_eq!(reopened.knowledge.value(&location, Property::Name), None);
        discard(&reopened.knowledge);
        discard(&recovered.knowledge);
        assert!(orphans_in(&dirs.working).is_empty());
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

        // Reopened while the original binary is unchanged: it is used.
        let opened = open_in(&dirs, &file).unwrap();
        assert_eq!(opened.programs[0].image, program.image);
        assert_eq!(opened.programs[0].source, binary);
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

        // The original is gone: the embedded bytes are unpacked instead.
        std::fs::remove_file(&binary).unwrap();
        let moved = open_in(&dirs, &file).unwrap();
        assert!(
            moved.programs[0]
                .source
                .starts_with(dir.0.join("cache/kirin/sources"))
        );
        assert_eq!(
            std::fs::read(&moved.programs[0].source).unwrap(),
            b"\x7fELF pretend binary"
        );
        discard(&moved.knowledge);
        // A changed original is not trusted either.
        std::fs::write(&binary, b"different").unwrap();
        let changed = open_in(&dirs, &file).unwrap();
        assert_ne!(changed.programs[0].source, binary);
        discard(&changed.knowledge);

        // Not a project: refused, and no working copy is left behind.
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
        use crate::memory_layout::{Backing, Layout};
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
            // Joined with the platform's separator, as tabs show them.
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
        // The layout survives a round trip through the editor's model.
        assert_eq!(
            Layout::from_program(&mapped).blocks[0].backing,
            layout.blocks[0].backing
        );

        // Saved and reopened without the original: the copy is unpacked.
        let saved = dir.0.join("fw.kirin");
        save(&edited, &saved).unwrap();
        discard(&edited);
        std::fs::remove_file(&rom).unwrap();
        let opened = open_in(&dirs, &saved).unwrap();
        let location = kirin_kuna::source::location(&file.id).unwrap();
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
}
