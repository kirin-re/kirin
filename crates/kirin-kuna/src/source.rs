//! Source files: read or mapped once, hashed once, re-verified with a `stat`.
//!
//! Large inputs are memory-mapped, so their bytes are paged in on demand and
//! shared by every memory block without copies. Small inputs are read into memory,
//! which is also immune to the file changing underneath. A mapped file that is
//! truncated in place while open is outside what a mapping can defend against;
//! replacing the file (the usual way tools write output) leaves the mapping intact.
use crate::{Cancellation, Error, Result};
use kirin_domain::bytes::Bytes;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    io::Read,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

/// Files at least this large are mapped rather than read.
const MAP_THRESHOLD: u64 = 64 << 20;
/// Hash in pieces so cancellation stays responsive on multi-GiB inputs.
const HASH_CHUNK: usize = 16 << 20;

/// Cheap evidence that a file is unchanged: any write or replacement alters it.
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

/// An opened source: its bytes, the stamp they were read under, and their hash.
pub struct Source {
    pub bytes: Bytes,
    pub(crate) stamp: Stamp,
    pub identity: String,
}

/// Identities already computed, keyed by path and valid while the stamp matches.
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

/// Where the bytes of each known content identity can be read. Identities
/// are content hashes, so any path that still verifies is right, whichever
/// project registered it. Projects register every file they embed.
static LOCATIONS: Mutex<Option<HashMap<String, PathBuf>>> = Mutex::new(None);

/// Records that `path` holds the bytes of `identity` (checked when read).
pub fn register(identity: &str, path: &Path) {
    LOCATIONS
        .lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .insert(identity.to_owned(), path.to_path_buf());
}
/// Where the bytes of `identity` were registered, if anywhere.
pub fn location(identity: &str) -> Option<PathBuf> {
    LOCATIONS.lock().unwrap().as_ref()?.get(identity).cloned()
}
/// The registered file holding `identity`, verified to still hold it.
pub fn by_identity(identity: &str, cancel: &Cancellation) -> Result<Source> {
    let path = location(identity).ok_or_else(|| {
        Error::Engine(format!(
            "The file {} is not available; open the project that holds it",
            short(identity)
        ))
    })?;
    verified(&path, identity, cancel)
}
/// The length of the registered file holding `identity`, if it is there.
pub fn registered_length(identity: &str) -> Option<u64> {
    std::fs::metadata(location(identity)?).ok().map(|m| m.len())
}
fn short(identity: &str) -> &str {
    let hash = identity.strip_prefix("sha256:").unwrap_or(identity);
    &hash[..hash.len().min(12)]
}

pub(crate) fn load(path: &Path) -> Result<(Bytes, Stamp)> {
    let mut file = std::fs::File::open(path)?;
    let stamp = Stamp::of(&file.metadata()?);
    let bytes = if stamp.length >= MAP_THRESHOLD {
        // SAFETY: the mapping is read-only and private to this process. Its
        // contents are only trusted after hashing and while the stamp matches.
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
/// The file's content hash, without rereading a file already hashed unchanged.
pub fn identity(path: &Path, cancel: &Cancellation) -> Result<String> {
    if let Some(identity) = recall(path, Stamp::read(path)?) {
        return Ok(identity);
    }
    Ok(open(path, cancel)?.identity)
}
/// Fails unless the file still has the expected content hash.
pub fn verify(path: &Path, expected: &str, cancel: &Cancellation) -> Result<()> {
    if identity(path, cancel)? != expected {
        return Err(changed());
    }
    Ok(())
}
/// Opens the file, failing unless it has the expected content hash.
pub fn verified(path: &Path, expected: &str, cancel: &Cancellation) -> Result<Source> {
    let source = open(path, cancel)?;
    if source.identity != expected {
        return Err(changed());
    }
    Ok(source)
}
/// The stamp under which the file was verified to have the expected hash.
pub(crate) fn verified_stamp(path: &Path, expected: &str, cancel: &Cancellation) -> Result<Stamp> {
    let stamp = Stamp::read(path)?;
    match recall(path, stamp) {
        Some(identity) if identity == expected => Ok(stamp),
        Some(_) => Err(changed()),
        None => Ok(verified(path, expected, cancel)?.stamp),
    }
}
/// The file's bytes without rehashing, provided it still has `stamp`.
pub(crate) fn unchanged(path: &Path, stamp: Stamp) -> Result<Bytes> {
    let (bytes, loaded) = load(path)?;
    if loaded != stamp || Stamp::read(path)? != stamp {
        return Err(changed());
    }
    Ok(bytes)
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
