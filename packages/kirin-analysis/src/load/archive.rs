//! Import of single members from static libraries (`ar` archives).
//!
//! A static library is an `ar` archive of object files. Kirin lists its members with the engine and
//! imports one member at a time.
//!
//! The engine loads a member as an object file by its selector. A selector is the member name, or
//! `name#K` for the K-th of several members with the same name.

use crate::{Cancellation, Engine, Error, Result};
use kirin_core::{bytes::Bytes, program::ArchiveMember};
use kirin_engine_protocol::{Query, Reply};
use sha2::{Digest, Sha256};
use std::path::Path;

/// Member of a static library as the engine lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    /// Engine selector of the member (`name` or `name#K`).
    pub selector: String,

    /// Size of the member in bytes.
    pub size: u64,

    /// If true, the engine can load the member as an object file.
    pub object: bool,
}

/// Returns the content identity of an archive member.
///
/// The identity is built from the identity of the archive and the member selector. Members of
/// different archives, or with different selectors, therefore have different identities, and caches
/// and project knowledge never mix them up.
pub fn identity(member: &ArchiveMember) -> String {
    let mut hash = Sha256::new();
    hash.update(b"kirin archive member\0");
    hash.update(member.archive.as_bytes());
    hash.update(b"\0");
    hash.update(member.selector.as_bytes());
    format!("sha256:{:x}", hash.finalize())
}

/// Returns `true` if `bytes` start like an `ar` archive.
///
/// GNU, BSD, and COFF `.lib` archives qualify, and so do thin archives.
pub fn is_archive(bytes: &[u8]) -> bool {
    bytes.starts_with(b"!<arch>\n") || bytes.starts_with(b"!<thin>\n")
}

/// Returns the file that a member of a thin archive refers to.
///
/// A thin archive contains paths instead of members. The engine loads such a member exactly as
/// it loads the file itself, so the import uses the file in its place.
///
/// A relative path is resolved against the archive directory. `ar` does the same. Only a
/// regular file is accepted.
///
/// This reads the first bytes of `archive`, so call it on a worker thread.
///
/// # Returns
///
/// Returns `Ok(None)` if `archive` is not a thin archive.
///
/// # Errors
///
/// Returns `Error::Unsupported` if `archive` cannot be read or the member file is missing.
pub fn thin_member(archive: &Path, selector: &str) -> Result<Option<std::path::PathBuf>> {
    use std::io::Read;
    let mut header = [0u8; 8];
    std::fs::File::open(archive)
        .and_then(|mut file| file.read_exact(&mut header))
        .map_err(|e| Error::Unsupported(format!("{}: {e}", archive.display())))?;
    if &header != b"!<thin>\n" {
        return Ok(None);
    }
    let name = Path::new(member_name(selector));
    let path = match archive.parent() {
        Some(directory) if name.is_relative() => directory.join(name),
        _ => name.to_path_buf(),
    };

    if !std::fs::metadata(&path).is_ok_and(|m| m.is_file()) {
        return Err(Error::Unsupported(format!(
            "The thin archive's member {} is missing",
            path.display()
        )));
    }

    Ok(Some(path))
}

/// Returns the member name in `selector` without the `#K` suffix.
pub fn member_name(selector: &str) -> &str {
    match selector.rsplit_once('#') {
        Some((name, k)) if !k.is_empty() && k.bytes().all(|b| b.is_ascii_digit()) => name,
        _ => selector,
    }
}

impl Engine {
    /// Lists the members of `archive` in archive order as the engine reports them.
    pub fn archive_members(&self, archive: &Path, cancel: &Cancellation) -> Result<Vec<Member>> {
        let query = Query::ArchiveMembers {
            path: archive.to_owned(),
        };
        let Reply::ArchiveMembers(members) = self.query(&query, cancel, false)? else {
            return Err(crate::engine::unexpected());
        };
        Ok(members
            .into_iter()
            .map(|member| Member {
                selector: member.selector,
                size: member.size,
                object: member.object,
            })
            .collect())
    }
}

/// Returns the bytes of the member `selector` and their offset in the archive file.
///
/// The bytes are a window into `archive`, not a copy. If several members have the same name,
/// `selector` must include the `#K` suffix.
///
/// # Errors
///
/// Returns `Error::Unsupported` for a thin or malformed archive, or if no member matches.
pub fn member_bytes(archive: &Bytes, selector: &str) -> Result<(Bytes, u64)> {
    let file = object::read::archive::ArchiveFile::parse(&**archive)
        .map_err(|e| Error::Unsupported(format!("Invalid archive: {e}")))?;
    if file.is_thin() {
        return Err(Error::Unsupported(
            "Thin archives name their members' files instead of holding them; import those files"
                .into(),
        ));
    }
    let mut members = Vec::new();

    for member in file.members() {
        let member = member.map_err(|e| Error::Unsupported(format!("Invalid archive: {e}")))?;
        members.push(member);
    }
    let name = |member: &object::read::archive::ArchiveMember| {
        String::from_utf8_lossy(member.name()).into_owned()
    };
    let wanted = member_name(selector);
    let same: Vec<_> = members.iter().filter(|m| name(m) == wanted).collect();
    let member = match same.as_slice() {
        [only] if selector == wanted => *only,
        _ => {
            let k: usize = selector
                .strip_prefix(wanted)
                .and_then(|rest| rest.strip_prefix('#'))
                .and_then(|k| k.parse().ok())
                .ok_or_else(|| {
                    Error::Unsupported(format!("The archive has no member {selector}"))
                })?;
            same.get(k.wrapping_sub(1)).copied().ok_or_else(|| {
                Error::Unsupported(format!("The archive has no member {selector}"))
            })?
        }
    };
    let (offset, size) = member.file_range();
    let start =
        usize::try_from(offset).map_err(|_| Error::Unsupported("Member too large".into()))?;
    let end = start
        .checked_add(
            usize::try_from(size).map_err(|_| Error::Unsupported("Member too large".into()))?,
        )
        .ok_or_else(|| Error::Unsupported("Member too large".into()))?;
    let bytes = archive
        .slice(start..end)
        .ok_or_else(|| Error::Unsupported("Member lies outside the archive".into()))?;

    Ok((bytes, offset))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selectors_name_members_and_their_occurrence() {
        assert_eq!(member_name("x.o"), "x.o");
        assert_eq!(member_name("x.o#2"), "x.o");
        assert_eq!(member_name("odd#name"), "odd#name");
        let one = ArchiveMember {
            archive: "sha256:aa".into(),
            selector: "x.o#1".into(),
        };
        let two = ArchiveMember {
            selector: "x.o#2".into(),
            ..one.clone()
        };
        assert_ne!(identity(&one), identity(&two));
        assert!(identity(&one).starts_with("sha256:"));
        assert!(is_archive(b"!<arch>\nrest"));
        assert!(!is_archive(b"\x7fELF"));
    }

    #[test]
    fn thin_members_are_their_own_files() {
        let directory = std::env::temp_dir().join(format!("kirin-thin-{}", std::process::id()));
        std::fs::create_dir_all(directory.join("sub")).unwrap();
        std::fs::write(directory.join("sub/a.o"), b"\x7fELF").unwrap();
        let thin = directory.join("thin.a");
        std::fs::write(&thin, b"!<thin>\n").unwrap();
        let fat = directory.join("fat.a");
        std::fs::write(&fat, b"!<arch>\n").unwrap();
        assert_eq!(
            thin_member(&thin, "sub/a.o#2").unwrap(),
            Some(directory.join("sub/a.o"))
        );
        assert!(thin_member(&thin, "gone.o").is_err());
        assert_eq!(thin_member(&fat, "sub/a.o").unwrap(), None);
        std::fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn members_are_found_by_name_and_occurrence() {
        fn entry(name: &str, data: &[u8]) -> Vec<u8> {
            let mut header = format!(
                "{:<16}{:<12}{:<6}{:<6}{:<8}{:<10}`\n",
                format!("{name}/"),
                0,
                0,
                0,
                644,
                data.len()
            )
            .into_bytes();
            header.extend_from_slice(data);

            if data.len() % 2 == 1 {
                header.push(b'\n');
            }

            header
        }
        let mut archive = b"!<arch>\n".to_vec();
        archive.extend(entry("x.o", b"first"));
        archive.extend(entry("y.o", b"other"));
        archive.extend(entry("x.o", b"second!"));
        let bytes = Bytes::new(std::sync::Arc::new(archive));
        let read = |selector| member_bytes(&bytes, selector).map(|(b, _)| b.to_vec());
        assert_eq!(read("y.o").unwrap(), b"other");
        assert_eq!(read("x.o#1").unwrap(), b"first");
        assert_eq!(read("x.o#2").unwrap(), b"second!");
        assert!(
            read("x.o").is_err(),
            "an ambiguous name needs its occurrence"
        );
        assert!(read("x.o#3").is_err());
        assert!(read("z.o").is_err());
    }
}
