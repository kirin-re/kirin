//! Working copies, the private file that an open project edits.
//!
//! While a working copy is open, its process holds a lock on `COPY.lock`, and
//! `COPY.json` records which project file it belongs to and which revision that file
//! holds ([`Owner`]). A copy that no process holds was left by a Kirin that stopped
//! without closing its project. [`orphans`] lists those with changes that the project
//! file lacks, for the user to recover ([`recover`]) or discard ([`discard_orphan`]).

use super::{Directories, EXTENSION, Opened, open_in};
use crate::knowledge::Knowledge;
use kirin_project::Store;
use std::path::{Path, PathBuf};

/// Returns the directory where working copies of open projects live.
pub fn working_directory() -> Result<PathBuf, String> {
    Ok(kirin_analysis::paths::state()
        .ok_or("No home folder to keep working copies in")?
        .join("working"))
}

/// Project and revision that a working copy belongs to, kept beside it as `COPY.json`.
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

/// Takes the lock on `working`, returning `false` when another process holds it.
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

pub(super) fn release(working: &Path) {
    if let Some(locks) = LOCKS.lock().unwrap().as_mut() {
        locks.remove(working);
    }
}

/// Records what the working copy at `working` belongs to.
pub(super) fn record_owner(working: &Path, owner: &Owner) {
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

/// Returns a fresh, unique working-copy path, locked by this process.
pub(super) fn new_working_path(directory: &Path) -> Result<PathBuf, String> {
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

/// A working copy left by a Kirin that stopped without closing its project, holding
/// changes that its project file lacks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Orphan {
    /// Path of the working copy.
    pub working: PathBuf,

    /// The project file; `None` for an untitled project.
    pub file: Option<PathBuf>,

    /// Project name for the recovery prompt.
    pub name: String,

    /// The revision the project file holds.
    pub saved: u64,

    /// When the copy last changed.
    pub changed: std::time::SystemTime,
}

/// Returns the working copies that no running Kirin holds and that have changes to
/// recover, newest first.
///
/// Copies with nothing unsaved are removed. Each one listed stays locked by this process
/// until it is recovered or discarded, so a second Kirin does not offer it too.
pub fn orphans() -> Vec<Orphan> {
    working_directory().map_or_else(|_| Vec::new(), |dir| orphans_in(&dir))
}

/// Returns the orphaned working copies in `directory`, newest first.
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

pub(super) fn remove_working_files(working: &Path) {
    let _ = std::fs::remove_file(working);

    for extension in ["journal", "json", "lock"] {
        let _ = std::fs::remove_file(sidecar(working, extension));
    }
    let mut journal = working.as_os_str().to_owned();
    journal.push("-journal");
    let _ = std::fs::remove_file(journal);
}

/// Opens the left working copy `orphan` as its project, with the changes that its file
/// lacks still unsaved, and deletes the left copy.
pub fn recover(orphan: &Orphan) -> Result<Opened, String> {
    recover_in(&Directories::standard()?, orphan)
}

/// Opens `orphan` like [`recover`], with `dirs` as its directories.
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

/// Deletes a project's working copy once its project is closed.
///
/// Only files named like working copies are removed.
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        knowledge::Property,
        project::{
            create_in, save,
            tests::{imported, scratch},
        },
    };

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
}
