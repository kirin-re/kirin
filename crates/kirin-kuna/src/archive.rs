//! Static libraries (`ar` archives): their members, each a relocatable
//! object the engine loads with `--member`. A member is named the way the
//! engine selects it: its name, or `name#K` for the K-th of several
//! members with one name.
use crate::{Cancellation, Error, Kuna, Result};
use kirin_domain::{bytes::Bytes, program::ArchiveMember};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{ffi::OsStr, path::Path};

/// One member, as the engine lists it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Member {
    /// The engine's selector: `name` or `name#K`.
    #[serde(rename = "name")]
    pub selector: String,
    pub size: u64,
    /// Whether the engine can load it as an object file.
    pub object: bool,
}

#[derive(Deserialize)]
struct Listing {
    members: Vec<Member>,
}

/// The member's identity: the archive's bytes and which member it is, so
/// the same object in two archives, or two members of one name, never
/// share caches or project knowledge.
pub fn identity(member: &ArchiveMember) -> String {
    let mut hash = Sha256::new();
    hash.update(b"kirin archive member\0");
    hash.update(member.archive.as_bytes());
    hash.update(b"\0");
    hash.update(member.selector.as_bytes());
    format!("sha256:{:x}", hash.finalize())
}

/// Whether `bytes` start like an `ar` archive (GNU, BSD or COFF `.lib`).
pub fn is_archive(bytes: &[u8]) -> bool {
    bytes.starts_with(b"!<arch>\n") || bytes.starts_with(b"!<thin>\n")
}

/// The name a member's selector shows, without `#K`.
pub fn member_name(selector: &str) -> &str {
    match selector.rsplit_once('#') {
        Some((name, k)) if !k.is_empty() && k.bytes().all(|b| b.is_ascii_digit()) => name,
        _ => selector,
    }
}

impl Kuna {
    /// The archive's members, in archive order, as the engine lists them.
    pub fn archive_members(&self, archive: &Path, cancel: &Cancellation) -> Result<Vec<Member>> {
        self.version(cancel)?;
        let listing: Listing = self.query(
            &[
                OsStr::new("functions"),
                archive.as_os_str(),
                OsStr::new("--member"),
                OsStr::new("--json"),
            ],
            cancel,
        )?;
        Ok(listing.members)
    }
}

/// The bytes of the member `selector` within `archive`, a window into it,
/// and where they start in the archive file.
pub(crate) fn member_bytes(archive: &Bytes, selector: &str) -> Result<(Bytes, u64)> {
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
