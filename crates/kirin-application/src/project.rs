//! Projects: one `.kirin` file per analysis, holding the user's knowledge and
//! the bytes of every file that backs its memory.
//!
//! An open project edits a private working copy, so every edit is durable at
//! once (and undo history with it) while the project file changes only on
//! Save. Closing a project, saved or not, deletes its working copy.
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

/// A fresh, unique working-copy path.
fn new_working_path(directory: &Path) -> Result<PathBuf, String> {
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
    let working = new_working_path(&dirs.working)?;
    let mut store = Store::create(&working, embedded.as_slice(), &[identity])
        .map_err(|e| format!("The project could not be created: {e}"))?;
    if let Some(raw) = &program.raw_image {
        let value = serde_json::json!({ "settings": raw });
        store
            .set_extension(
                0,
                RAW_IMPORT,
                &kirin_project::ExtensionData { schema: 2, value },
            )
            .map_err(|e| e.to_string())?;
    }
    drop(store);
    Knowledge::open_working(&working)
}

/// Extension holding a raw import's interpretation of its primary source.
const RAW_IMPORT: &str = "kirin.raw-import";

/// A project file opened into a working copy, ready to be analyzed.
pub struct Opened {
    pub knowledge: Knowledge,
    /// The program this project describes.
    pub image: String,
    /// A path holding the primary source's bytes for the engine: the
    /// original file when it is unchanged, else an unpacked copy.
    pub source: PathBuf,
    /// How to interpret the source when it has no executable header.
    pub raw: Option<RawImage>,
}

/// The program a project file describes, read without opening it.
pub fn image_of(file: &Path) -> Result<String, String> {
    Store::open(file)
        .and_then(|store| store.snapshot())
        .map_err(|e| e.to_string())?
        .images
        .first()
        .map(|image| image.id.clone())
        .ok_or_else(|| "The project describes no program".into())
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
    let image = snapshot
        .images
        .first()
        .ok_or("The project describes no program")?
        .clone();
    let primary = image
        .primary_source
        .clone()
        .ok_or("The project has no embedded source file")?;
    let working = new_working_path(&dirs.working)?;
    std::fs::copy(file, &working).map_err(|e| format!("The project could not be read: {e}"))?;
    let result = (|| {
        let knowledge = Knowledge::open_working(&working)?;
        let store = Store::open(&working).map_err(|e| e.to_string())?;
        let source = locate(&store, &snapshot.sources, &primary, &dirs.unpacked)?;
        let raw = match snapshot.extensions.get(RAW_IMPORT) {
            Some(data) => Some(
                serde_json::from_value::<RawImage>(data.value["settings"].clone())
                    .map_err(|e| format!("The project's import settings are invalid: {e}"))?,
            ),
            None => None,
        };
        Ok(Opened {
            knowledge,
            image: image.id.clone(),
            source,
            raw,
        })
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&working);
    }
    result
}

/// A path with `id`'s bytes: the original file if it still holds them, else
/// a copy unpacked from the project (reused while it verifies).
fn locate(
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

/// Writes the project to `file`, replacing it atomically.
pub fn save(knowledge: &Knowledge, file: &Path) -> Result<(), String> {
    Store::open(knowledge.project_path())
        .and_then(|store| store.save_to(file))
        .map_err(|e| format!("The project could not be saved: {e}"))
}

/// Deletes a project's working copy, once its project is closed. Only
/// files named like working copies are removed.
pub fn discard(knowledge: &Knowledge) {
    let path = knowledge.project_path();
    let working = path
        .parent()
        .is_some_and(|dir| dir.ends_with("kirin/working") || dir.ends_with("working"));
    if working && path.extension().is_some_and(|ext| ext == EXTENSION) {
        let _ = std::fs::remove_file(path);
        let mut journal = path.as_os_str().to_owned();
        journal.push("-journal");
        let _ = std::fs::remove_file(journal);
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
        assert_eq!(opened.image, program.image);
        assert_eq!(opened.source, binary);
        assert!(opened.raw.is_none());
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
        assert!(moved.source.starts_with(dir.0.join("cache/kirin/sources")));
        assert_eq!(
            std::fs::read(&moved.source).unwrap(),
            b"\x7fELF pretend binary"
        );
        discard(&moved.knowledge);
        // A changed original is not trusted either.
        std::fs::write(&binary, b"different").unwrap();
        let changed = open_in(&dirs, &file).unwrap();
        assert_ne!(changed.source, binary);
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
}
