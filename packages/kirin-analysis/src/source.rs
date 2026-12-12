//! Content identity of input files.
//!
//! Kirin identifies input files by the hash of their content.
//!
//! Each file is read or mapped once and hashed once. Later checks compare file metadata instead of
//! hashing the file again.
//!
//! Large inputs are memory-mapped. Their bytes are paged in on demand and shared by every memory
//! block without copies. Small inputs are read into memory, and later changes to the file do not
//! affect them. Nothing protects a mapping against a file that is truncated in place while it is
//! open. On Unix, replacing the file leaves an existing mapping intact, and most tools write their
//! output that way.

use crate::{Cancellation, Error, Result};
use kirin_core::bytes::Bytes;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    io::Read,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

/// Size in bytes from which files are mapped instead of read.
const MAP_THRESHOLD: u64 = 64 << 20;

/// Size in bytes of each piece that is hashed at a time. Cancellation is checked between pieces, so
/// it stays responsive on large inputs.
const HASH_CHUNK: usize = 16 << 20;

/// File metadata recorded when a file is read.
///
/// Comparing stamps is a cheap way to check that a file is unchanged since it was hashed. Writing
/// or replacing the file changes the stamp.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Stamp {
    length: u64,
    modified: Option<std::time::SystemTime>,
    #[cfg(unix)]
    changed: (i64, i64, u64, u64),
}

impl Stamp {
    pub(crate) fn read(path: &Path) -> Result<Self> {
        Ok(Self::of(&std::fs::metadata(path)?))
    }

    fn of(metadata: &std::fs::Metadata) -> Self {
        Self {
            length: metadata.len(),
            modified: metadata.modified().ok(),
            #[cfg(unix)]
            changed: {
                use std::os::unix::fs::MetadataExt;
                (
                    metadata.ctime(),
                    metadata.ctime_nsec(),
                    metadata.dev(),
                    metadata.ino(),
                )
            },
        }
    }
}

/// Input file that has been opened and hashed.
pub struct Source {
    /// Bytes of the file. A large file is memory-mapped, and a small one is read into memory.
    pub bytes: Bytes,
    pub(crate) stamp: Stamp,

    /// Content hash in the form `sha256:<hex>`.
    pub identity: String,
}

/// Identities already computed keyed by path. An identity is valid while the stamp still matches.
static VERIFIED: Mutex<Option<HashMap<PathBuf, (Stamp, String)>>> = Mutex::new(None);

fn remember(path: &Path, stamp: Stamp, identity: &str) {
    VERIFIED
        .lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .insert(path.to_path_buf(), (stamp, identity.to_owned()));
}

fn recall(path: &Path, stamp: Stamp) -> Option<String> {
    VERIFIED
        .lock()
        .unwrap()
        .as_ref()?
        .get(path)
        .filter(|(known, _)| *known == stamp)
        .map(|(_, identity)| identity.clone())
}

/// Paths of files with known content identities keyed by identity.
///
/// Because an identity is a content hash, the bytes can be read from any registered path that still
/// verifies, whichever project registered it. Projects register every file that they embed.
static LOCATIONS: Mutex<Option<HashMap<String, PathBuf>>> = Mutex::new(None);

/// Registers `path` as a file with the content identity `identity`.
///
/// The path is not checked here. Readers verify the hash when they open the file.
pub fn register(identity: &str, path: &Path) {
    LOCATIONS
        .lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .insert(identity.to_owned(), path.to_path_buf());
}

/// Returns the path registered for `identity`, or `None` if no path is registered.
pub fn location(identity: &str) -> Option<PathBuf> {
    LOCATIONS.lock().unwrap().as_ref()?.get(identity).cloned()
}

/// Opens the file registered for `identity` and verifies that it still has that hash.
///
/// # Errors
///
/// Returns `Error::Engine` if no file is registered for `identity`, or if the registered
/// file no longer has that content hash.
pub fn by_identity(identity: &str, cancel: &Cancellation) -> Result<Source> {
    let path = location(identity).ok_or_else(|| {
        Error::Engine(format!(
            "The file {} is not available; open the project that holds it",
            short(identity)
        ))
    })?;

    verified(&path, identity, cancel)
}

/// Returns the length of the file registered for `identity`.
///
/// Returns `None` if no file is registered or its metadata cannot be read.
pub fn registered_length(identity: &str) -> Option<u64> {
    std::fs::metadata(location(identity)?).ok().map(|m| m.len())
}

fn short(identity: &str) -> &str {
    let hash = identity.strip_prefix("sha256:").unwrap_or(identity);
    &hash[..hash.len().min(12)]
}

/// Reads `path` without hashing it. A large file is memory-mapped.
///
/// Use this for files that are checked another way (e.g. a debug file matched by its build
/// ID).
pub fn read(path: &Path) -> Result<Bytes> {
    load(path).map(|(bytes, _)| bytes)
}

pub(crate) fn load(path: &Path) -> Result<(Bytes, Stamp)> {
    let mut file = std::fs::File::open(path)?;
    let stamp = Stamp::of(&file.metadata()?);
    let bytes = if stamp.length >= MAP_THRESHOLD {
        // SAFETY: the mapping is read-only. It is shared, so another process can change the
        // file under it. The bytes are trusted only after hashing and while the stamp matches.
        let map = unsafe { memmap2::Mmap::map(&file)? };
        #[cfg(unix)]
        let _ = map.advise(memmap2::Advice::Random);
        Bytes::new(Arc::new(map))
    } else {
        let mut bytes = Vec::with_capacity(stamp.length as usize);
        file.read_to_end(&mut bytes)?;
        bytes.into()
    };

    Ok((bytes, stamp))
}

/// Opens `path` and computes its content hash.
///
/// The hash is cached per path and reused while the file stamp matches.
///
/// # Errors
///
/// Returns `Error::Cancelled` if `cancel` fires while hashing, and `Error::Engine` if the
/// file changes while it is read.
pub fn open(path: &Path, cancel: &Cancellation) -> Result<Source> {
    let (bytes, stamp) = load(path)?;
    if let Some(identity) = recall(path, stamp)
        && Stamp::read(path)? == stamp
    {
        return Ok(Source {
            bytes,
            stamp,
            identity,
        });
    }
    let mut hash = Sha256::new();

    for chunk in bytes.chunks(HASH_CHUNK) {
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        hash.update(chunk);
    }
    if Stamp::read(path)? != stamp || bytes.len() as u64 != stamp.length {
        return Err(Error::Engine(
            "Input changed while it was read; try again".into(),
        ));
    }
    let identity = format!("sha256:{:x}", hash.finalize());
    remember(path, stamp, &identity);
    Ok(Source {
        bytes,
        stamp,
        identity,
    })
}

/// Returns the content hash of `path`.
///
/// A file that was already hashed and has not changed since is not read again.
pub fn identity(path: &Path, cancel: &Cancellation) -> Result<String> {
    if let Some(identity) = recall(path, Stamp::read(path)?) {
        return Ok(identity);
    }
    Ok(open(path, cancel)?.identity)
}

/// Checks that `path` still has the content hash `expected`.
///
/// # Errors
///
/// - `Error::Engine` if the hash differs.
/// - `Error::Cancelled` if `cancel` fires while the file is hashed.
pub fn verify(path: &Path, expected: &str, cancel: &Cancellation) -> Result<()> {
    if identity(path, cancel)? != expected {
        return Err(changed());
    }
    Ok(())
}

/// Opens `path` and checks that it has the content hash `expected`.
///
/// # Errors
///
/// - `Error::Engine` if the hash differs.
/// - `Error::Cancelled` if `cancel` fires while the file is hashed.
pub fn verified(path: &Path, expected: &str, cancel: &Cancellation) -> Result<Source> {
    let source = open(path, cancel)?;
    if source.identity != expected {
        return Err(changed());
    }
    Ok(source)
}

/// Returns the stamp under which `path` was verified to have the hash `expected`.
pub(crate) fn verified_stamp(path: &Path, expected: &str, cancel: &Cancellation) -> Result<Stamp> {
    let stamp = Stamp::read(path)?;

    match recall(path, stamp) {
        Some(identity) if identity == expected => Ok(stamp),
        Some(_) => Err(changed()),
        None => Ok(verified(path, expected, cancel)?.stamp),
    }
}

pub(crate) fn changed() -> Error {
    Error::Engine("Input changed since it was imported; import it again".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn identities_are_cached_until_the_file_changes() {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        std::io::Write::write_all(&mut file, b"first").unwrap();
        let cancel = Cancellation::default();
        let first = open(file.path(), &cancel).unwrap();
        assert_eq!(&*first.bytes, b"first");
        assert_eq!(identity(file.path(), &cancel).unwrap(), first.identity);
        verify(file.path(), &first.identity, &cancel).unwrap();
        std::fs::write(file.path(), b"second").unwrap();
        assert_ne!(identity(file.path(), &cancel).unwrap(), first.identity);
        assert!(verify(file.path(), &first.identity, &cancel).is_err());
        let cancelled = Cancellation::default();
        cancelled.cancel();
        std::fs::write(file.path(), b"third").unwrap();
        assert!(matches!(
            open(file.path(), &cancelled),
            Err(Error::Cancelled)
        ));
    }

    #[test]
    fn large_files_are_mapped_and_shared_without_copies() {
        let file = tempfile::NamedTempFile::new().unwrap();
        file.as_file().set_len(MAP_THRESHOLD).unwrap();
        let source = open(file.path(), &Cancellation::default()).unwrap();
        let window = source.bytes.slice(4096..8192).unwrap();
        assert_eq!(window.len(), 4096);
        assert!(std::ptr::eq(window.as_ptr(), source.bytes[4096..].as_ptr()));
    }
}
