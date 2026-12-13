//! Debug info that distributions ship in a separate file.
//!
//! Kirin looks for the separate file in the places where GDB looks for it.
//!
//! Separate debug files are located from a stripped ELF binary in one of two ways:
//!
//! - A build ID note. The file is looked up as `/usr/lib/debug/.build-id/xx/yyyy.debug`.
//! - A `.gnu_debuglink` section, which contains a file name and a CRC-32. The file is looked up
//!   beside the program, in its `.debug` folder, and under each debug root in the program's
//!   directory path.
//!
//! A debug file that dwz has shrunk also has a `.gnu_debugaltlink` section with the path and build
//! ID of a supplementary file. The supplementary file is looked up beside the debug file first,
//! then by build ID under the debug roots.
//!
//! Every candidate must contain DWARF and match the build ID, or the link CRC when the program has
//! no build ID. A project embeds the debug files that its analysis read. When the project opens,
//! they are registered by build ID and CRC ([`register`]), so they are still found after the
//! program moves. A debug file chosen by the user is registered the same way.

use object::{Object, ObjectSection};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Mutex,
};

/// Returns the directories where distributions install debug files.
///
/// Inside a Flatpak sandbox, `/usr` belongs to the runtime. The host's `/usr/lib/debug` is then
/// under `/run/host`, if the sandbox may read the host system. Outside a sandbox,
/// `/run/host` does not exist, and searching it finds nothing.
pub fn roots() -> Vec<PathBuf> {
    vec![
        PathBuf::from("/usr/lib/debug"),
        PathBuf::from("/run/host/usr/lib/debug"),
    ]
}

// Build ID and debug link of a program's separate debug file.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Wanted {
    build_id: Option<Vec<u8>>,
    // File name and CRC-32 of the whole debug file. They are read from `.gnu_debuglink`.
    link: Option<(String, u32)>,
}

impl Wanted {
    fn of(file: &object::File) -> Option<Self> {
        let build_id = file.build_id().ok().flatten().map(<[u8]>::to_vec);
        let link = file
            .gnu_debuglink()
            .ok()
            .flatten()
            .map(|(name, crc)| (String::from_utf8_lossy(name).into_owned(), crc));
        (build_id.is_some() || link.is_some()).then_some(Self { build_id, link })
    }

    // Returns the file name that a user would search for. This is the link name if there is one,
    // or else the build-ID path.
    fn name(&self) -> String {
        match (&self.link, &self.build_id) {
            (Some((name, _)), _) => name.clone(),
            (None, Some(id)) => build_id_path(Path::new(""), id).display().to_string(),
            (None, None) => String::new(),
        }
    }

    fn key(&self) -> Option<Vec<u8>> {
        self.build_id
            .clone()
            .or_else(|| self.link.as_ref().map(|(_, crc)| crc_key(*crc)))
    }

    // Returns `true` if `bytes` contains DWARF and matches the build ID. Without a build ID, the
    // CRC must match.
    fn matches(&self, bytes: &[u8]) -> bool {
        let Ok(file) = object::File::parse(bytes) else {
            return false;
        };
        let identified = match (&self.build_id, &self.link) {
            (Some(id), _) => file.build_id().ok().flatten() == Some(id.as_slice()),
            (None, Some((_, crc))) => crc32fast::hash(bytes) == *crc,
            (None, None) => false,
        };
        identified && has_dwarf(&file)
    }
}

fn crc_key(crc: u32) -> Vec<u8> {
    [b"crc:".as_slice(), &crc.to_le_bytes()].concat()
}

// Returns `root/.build-id/xx/yyyy.debug` for build ID `id`.
fn build_id_path(root: &Path, id: &[u8]) -> PathBuf {
    let hex: String = id.iter().map(|b| format!("{b:02x}")).collect();
    let (first, rest) = hex.split_at(2.min(hex.len()));
    root.join(".build-id")
        .join(first)
        .join(format!("{rest}.debug"))
}

/// Returns `true` if the object file in `bytes` contains DWARF of its own.
///
/// Returns `false` if `bytes` is not an object file.
pub fn carries_dwarf(bytes: &[u8]) -> bool {
    object::File::parse(bytes).is_ok_and(|file| has_dwarf(&file))
}

// Returns `true` if `file` contains DWARF of its own. Stripped binaries can contain empty or NOBITS
// `.debug_info` placeholders, which do not count.
fn has_dwarf(file: &object::File) -> bool {
    [".debug_info", ".zdebug_info"].iter().any(|name| {
        file.section_by_name(name).is_some_and(|section| {
            section.size() > 0 && section.kind() != object::SectionKind::UninitializedData
        })
    })
}

// Debug files keyed by build ID or CRC key. They are registered from the files embedded in an open
// project and from files chosen by the user.
static REGISTERED: Mutex<Option<HashMap<Vec<u8>, PathBuf>>> = Mutex::new(None);

fn registered(key: &[u8]) -> Option<PathBuf> {
    REGISTERED.lock().unwrap().as_ref()?.get(key).cloned()
}

fn remember(key: Vec<u8>, path: &Path) {
    REGISTERED
        .lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .insert(key, path.to_owned());
}

/// Registers the debug file at `path` so that [`locate`] finds it by build ID or CRC.
///
/// The CRC key is for programs that refer to their debug file only by `.gnu_debuglink`. Files that
/// are not ELF, cannot be read, or contain no DWARF are ignored.
pub fn register(path: &Path) {
    use std::io::Read;
    let mut magic = [0u8; 4];
    let elf = std::fs::File::open(path)
        .and_then(|mut file| file.read_exact(&mut magic))
        .is_ok_and(|_| magic == *b"\x7fELF");
    if !elf {
        return;
    }

    let Ok(bytes) = crate::source::read(path) else {
        return;
    };
    let Ok(file) = object::File::parse(&*bytes) else {
        return;
    };

    if !has_dwarf(&file) {
        return;
    }

    if let Some(id) = file.build_id().ok().flatten() {
        remember(id.to_vec(), path);
    }

    remember(crc_key(crc32fast::hash(&bytes)), path);
}

/// Separate debug file that [`locate`] found and read.
pub struct Found {
    /// Path that the debug file was read from.
    pub path: PathBuf,

    /// Contents of the debug file.
    pub bytes: kirin_core::bytes::Bytes,

    /// Path and contents of the supplementary dwz file. It is `None` if the debug file does not
    /// refer to one.
    pub sup: Option<(PathBuf, kirin_core::bytes::Bytes)>,
}

/// Result of searching for a program's separate debug file.
pub enum Located {
    /// The debug file was found, and so was its supplementary file if it has one.
    Found(Found),

    /// The program has a debug link whose file was not found. Contains the file name to
    /// look for.
    Missing(String),
}

/// Locates the separate debug file of the program `object`, read from `source`.
///
/// # Returns
///
/// Returns `None` in these cases:
///
/// - The program is not ELF, or it has DWARF of its own.
/// - The program has neither a build ID nor a debug link.
/// - The program has only a build ID, and no file with that ID is found.
///   Nearly every program has a build ID, so this is not reported as missing.
///
/// Returns `Located::Missing` if the program has a debug link and the debug file or its
/// supplementary file is not found.
pub fn locate(object: &[u8], source: &Path) -> Option<Located> {
    locate_in(object, source, &roots())
}

/// Locates the separate debug file like [`locate`], searching `roots` instead of [`roots()`].
pub fn locate_in(object: &[u8], source: &Path, roots: &[PathBuf]) -> Option<Located> {
    let file = object::File::parse(object).ok()?;
    if !matches!(file.format(), object::BinaryFormat::Elf) || has_dwarf(&file) {
        return None;
    }

    let wanted = Wanted::of(&file)?;
    let mut candidates = Vec::new();

    if let Some(id) = &wanted.build_id {
        candidates.extend(roots.iter().map(|root| build_id_path(root, id)));
    }

    if let Some((name, _)) = &wanted.link {
        let directory = source.parent().unwrap_or(Path::new("."));
        candidates.push(directory.join(name));
        candidates.push(directory.join(".debug").join(name));
        let absolute = std::fs::canonicalize(directory).unwrap_or(directory.to_owned());
        let relative = absolute.strip_prefix("/").unwrap_or(&absolute);
        candidates.extend(roots.iter().map(|root| root.join(relative).join(name)));
    }

    candidates.extend(wanted.key().and_then(|key| registered(&key)));
    if let (Some(_), Some((_, crc))) = (&wanted.build_id, &wanted.link) {
        candidates.extend(registered(&crc_key(*crc)));
    }

    let Some((path, bytes)) = candidates.into_iter().find_map(|path| {
        // If the candidate is the program itself, it cannot contain the program's separate DWARF.
        if path.as_path() == source {
            return None;
        }
        let bytes = crate::source::read(&path).ok()?;
        wanted.matches(&bytes).then_some((path, bytes))
    }) else {
        // Only a debug link shows that the debug info was split off. A missing file is reported
        // only when there is a link. A build ID alone is looked up quietly, because nearly every
        // program has one.
        return wanted
            .link
            .is_some()
            .then(|| Located::Missing(wanted.name()));
    };

    let sup = match supplementary(&bytes, &path, roots) {
        Ok(sup) => sup,
        Err(name) => return Some(Located::Missing(name)),
    };

    Some(Located::Found(Found { path, bytes, sup }))
}

/// Finds the supplementary dwz file for the debug file `bytes` read from `path`.
///
/// For a program with its own DWARF, the caller passes the program as the debug file. The
/// supplementary file is searched for beside `path` under its name, then by build ID under `roots`,
/// and then among the registered files.
///
/// # Returns
///
/// Returns `Ok(None)` if `bytes` is not an object file or has no `.gnu_debugaltlink` section.
///
/// # Errors
///
/// Returns the file name of the supplementary file if it is named but not found.
pub fn supplementary(
    bytes: &[u8],
    path: &Path,
    roots: &[PathBuf],
) -> Result<Option<(PathBuf, kirin_core::bytes::Bytes)>, String> {
    let Ok(file) = object::File::parse(bytes) else {
        return Ok(None);
    };
    let Some((name, id)) = file.gnu_debugaltlink().ok().flatten() else {
        return Ok(None);
    };
    let name = PathBuf::from(String::from_utf8_lossy(name).into_owned());
    let wanted = Wanted {
        build_id: Some(id.to_vec()),
        link: None,
    };
    let mut candidates = vec![path.parent().unwrap_or(Path::new(".")).join(&name)];
    candidates.extend(roots.iter().map(|root| build_id_path(root, id)));
    candidates.extend(registered(id));
    candidates
        .into_iter()
        .find_map(|candidate| {
            let bytes = crate::source::read(&candidate).ok()?;
            wanted.matches(&bytes).then_some((candidate, bytes))
        })
        .map(Some)
        .ok_or_else(|| {
            name.file_name().map_or_else(
                || name.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            )
        })
}

/// Registers `path`, chosen by the user, as the separate debug file for `object`.
///
/// # Errors
///
/// Returns a user-facing message in any of these cases:
///
/// - `object` has neither a build ID nor a debug link.
/// - `path` cannot be read or contains no DWARF.
/// - `path` does not match the program's build ID or debug-link CRC.
pub fn choose(object: &[u8], path: &Path) -> Result<(), String> {
    let name = path
        .file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned();
    let file = object::File::parse(object).map_err(|e| e.to_string())?;
    let wanted = Wanted::of(&file).ok_or("This program names no separate debug file.")?;
    let bytes = crate::source::read(path).map_err(|e| format!("{name} could not be read: {e}"))?;
    let Ok(chosen) = object::File::parse(&*bytes) else {
        return Err(format!("{name} is not a debug file."));
    };

    if !has_dwarf(&chosen) {
        return Err(format!("{name} holds no debug information."));
    }

    if !wanted.matches(&bytes) {
        return Err(format!(
            "{name} belongs to a different build: its build ID does not match this program's."
        ));
    }

    register(path);

    Ok(())
}

#[cfg(test)]
mod tests {
    #[core::prelude::v1::test]
    fn build_id_paths_split_the_first_byte() {
        assert_eq!(
            super::build_id_path(std::path::Path::new("/usr/lib/debug"), &[0xab, 0xcd, 0xef]),
            std::path::PathBuf::from("/usr/lib/debug/.build-id/ab/cdef.debug")
        );
    }
}
