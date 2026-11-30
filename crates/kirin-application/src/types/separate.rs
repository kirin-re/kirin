//! Debug info kept in a separate file, as distributions ship it: an ELF
//! stripped of its DWARF names its debug file by build ID (a note) and by
//! `.gnu_debuglink` (a file name and CRC-32), and is found where GDB looks:
//! `/usr/lib/debug/.build-id/xx/yyyy.debug`, then the link's name beside
//! the program, in its `.debug` folder and under `/usr/lib/debug` at the
//! program's folder. A debug file dwz shrank names a supplementary file
//! (`.gnu_debugaltlink`: a path and its build ID) holding what several
//! programs share; it is found by its path and its build ID the same way.
//!
//! Every candidate is checked: the build ID matches (else the link's CRC),
//! and it holds DWARF. A project embeds the files the analysis read, which
//! are registered by build ID when it opens ([`register`]), so a program
//! that moved still finds them; a file the user chooses is registered too.
use object::{Object, ObjectSection};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Mutex,
};

/// Where distributions install debug files.
pub const ROOT: &str = "/usr/lib/debug";

/// What a program says about its separate debug file.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Wanted {
    build_id: Option<Vec<u8>>,
    /// `.gnu_debuglink`: file name and CRC-32 of the whole file.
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
    /// The file name people would look for.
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
    /// Whether `bytes` is this debug file: matching ID (or CRC) and DWARF.
    fn matches(&self, bytes: &[u8]) -> bool {
        let Ok(file) = object::File::parse(bytes) else {
            return false;
        };
        let identified = match (&self.build_id, &self.link) {
            (Some(id), _) => file.build_id().ok().flatten() == Some(id.as_slice()),
            (None, Some((_, crc))) => crc32(bytes) == *crc,
            (None, None) => false,
        };
        identified && has_dwarf(&file)
    }
}

fn crc_key(crc: u32) -> Vec<u8> {
    [b"crc:".as_slice(), &crc.to_le_bytes()].concat()
}

/// `ROOT/.build-id/xx/yyyy.debug` for build ID `id`.
fn build_id_path(root: &Path, id: &[u8]) -> PathBuf {
    let hex: String = id.iter().map(|b| format!("{b:02x}")).collect();
    let (first, rest) = hex.split_at(2.min(hex.len()));
    root.join(".build-id")
        .join(first)
        .join(format!("{rest}.debug"))
}

/// Whether `file` carries DWARF of its own (not NOBITS placeholders).
pub fn has_dwarf(file: &object::File) -> bool {
    [".debug_info", ".zdebug_info"].iter().any(|name| {
        file.section_by_name(name).is_some_and(|section| {
            section.size() > 0 && section.kind() != object::SectionKind::UninitializedData
        })
    })
}

/// Debug files registered by build ID (or CRC key): embedded in an open
/// project, or chosen by the user.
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

/// Makes the debug file at `path` findable by its build ID (and its CRC,
/// for a program that names it only by link). Anything else is ignored.
pub fn register(path: &Path) {
    use std::io::Read;
    let mut magic = [0u8; 4];
    let elf = std::fs::File::open(path)
        .and_then(|mut file| file.read_exact(&mut magic))
        .is_ok_and(|_| magic == *b"\x7fELF");
    if !elf {
        return;
    }
    let Ok(bytes) = kirin_kuna::source::read(path) else {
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
    remember(crc_key(crc32(&bytes)), path);
}

/// A separate debug file, read.
pub struct Found {
    pub path: PathBuf,
    pub bytes: kirin_domain::bytes::Bytes,
    /// Its supplementary file, when it names one.
    pub sup: Option<(PathBuf, kirin_domain::bytes::Bytes)>,
}

/// What [`locate`] concluded about a program's separate debug file.
pub enum Located {
    Found(Found),
    /// Named but not found: the name to look for.
    Missing(String),
}

/// The separate debug file of `object` (the program, read from `source`);
/// `None` when it has DWARF of its own or names no debug file.
pub fn locate(object: &[u8], source: &Path) -> Option<Located> {
    locate_in(object, source, &[PathBuf::from(ROOT)])
}

/// As [`locate`], looking under `roots` instead of `/usr/lib/debug`.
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
        // A candidate that is the program itself never holds its DWARF.
        if path.as_path() == source {
            return None;
        }
        let bytes = kirin_kuna::source::read(&path).ok()?;
        wanted.matches(&bytes).then_some((path, bytes))
    }) else {
        // Only a link says the program was split; a build ID alone (nearly
        // every program has one) is looked up quietly.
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

/// The supplementary file the debug file `bytes` (at `path`; a program
/// with its own DWARF is its own debug file) names, found under `roots`
/// too; `Err` with its name when it names one that is not found.
pub fn supplementary(
    bytes: &[u8],
    path: &Path,
    roots: &[PathBuf],
) -> Result<Option<(PathBuf, kirin_domain::bytes::Bytes)>, String> {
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
            let bytes = kirin_kuna::source::read(&candidate).ok()?;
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

/// Makes `path`, chosen by the user, the debug file `object`'s analysis
/// reads, once it is checked to be the one the program names.
pub fn choose(object: &[u8], path: &Path) -> Result<(), String> {
    let name = path
        .file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned();
    let file = object::File::parse(object).map_err(|e| e.to_string())?;
    let wanted = Wanted::of(&file).ok_or("This program names no separate debug file.")?;
    let bytes =
        kirin_kuna::source::read(path).map_err(|e| format!("{name} could not be read: {e}"))?;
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

/// CRC-32 (IEEE), as `.gnu_debuglink` records it.
fn crc32(bytes: &[u8]) -> u32 {
    static TABLE: std::sync::OnceLock<[u32; 256]> = std::sync::OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut table = [0u32; 256];
        for (n, entry) in table.iter_mut().enumerate() {
            let mut c = n as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 {
                    0xEDB8_8320 ^ (c >> 1)
                } else {
                    c >> 1
                };
            }
            *entry = c;
        }
        table
    });
    !bytes.iter().fold(!0u32, |c, &b| {
        table[((c ^ u32::from(b)) & 0xff) as usize] ^ (c >> 8)
    })
}

#[cfg(test)]
mod tests {
    #[core::prelude::v1::test]
    fn crc32_is_ieee() {
        assert_eq!(super::crc32(b"123456789"), 0xCBF4_3926);
    }
    #[core::prelude::v1::test]
    fn build_id_paths_split_the_first_byte() {
        assert_eq!(
            super::build_id_path(std::path::Path::new("/usr/lib/debug"), &[0xab, 0xcd, 0xef]),
            std::path::PathBuf::from("/usr/lib/debug/.build-id/ab/cdef.debug")
        );
    }
}
