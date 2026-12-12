//! Writes the application's state files, such as the session, recent files, preferences, and
//! keyboard shortcuts.
//!
//! Every write replaces the file atomically, so readers never see a partial file.

use std::{fs, io, path::Path};

/// Saves `state` as pretty JSON, writing it atomically to `path`.
///
/// Creates the parent folder if it is missing.
///
/// # Errors
///
/// Returns serialization and file-system errors.
pub fn save<T: serde::Serialize>(path: &Path, state: &T) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    atomic_write(path, &serde_json::to_vec_pretty(state)?)
}

/// Replaces the file at `path` with `bytes` so that readers never see a partial file.
pub(crate) fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    atomic_write_with(path, |file| file.write_all(bytes))
}

/// Replaces the file at `path` with the output of `write`, never exposing a partial file.
///
/// The output goes to a temporary file beside `path`. The temporary file is renamed over
/// `path` only after `write` succeeds and the data is synced to disk. On failure the
/// temporary file is removed, and `path` still has its previous contents.
pub(crate) fn atomic_write_with(
    path: &Path,
    write: impl FnOnce(&mut fs::File) -> io::Result<()>,
) -> io::Result<()> {
    static NEXT_TEMP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let sequence = NEXT_TEMP.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let temporary = path.with_extension(format!("tmp-{}-{sequence}", std::process::id()));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)?;
    let result = (|| {
        write(&mut file)?;
        file.sync_all()?;
        fs::rename(&temporary, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

/// Writes the state file for save requests, skipping requests older than the latest one.
///
/// Writes take a lock, so they run one at a time. A final save on shutdown can wait behind a
/// write that is already in progress. An older request that is still waiting for the lock is
/// then skipped, so it cannot overwrite the newer state.
pub struct Writer {
    path: std::path::PathBuf,
    generation: std::sync::atomic::AtomicU64,
    lock: std::sync::Mutex<()>,
}

impl Writer {
    /// Creates a writer for the file at `path`.
    pub fn new(path: std::path::PathBuf) -> Self {
        Self {
            path,
            generation: std::sync::atomic::AtomicU64::new(0),
            lock: std::sync::Mutex::new(()),
        }
    }

    /// Starts a new save request and returns its generation.
    ///
    /// Every earlier generation is then stale. A [`Writer::write`] call with one of them writes
    /// nothing.
    pub fn request(&self) -> u64 {
        self.generation
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            + 1
    }

    /// Returns true if no request has started since `generation`.
    pub fn is_latest(&self, generation: u64) -> bool {
        generation == self.generation.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Writes `state` if `generation` is still the latest request.
    ///
    /// # Returns
    ///
    /// Returns `Ok(true)` if the file was written, and `Ok(false)` if a newer request has
    /// started since `generation`.
    ///
    /// # Errors
    ///
    /// Returns an error if the lock is poisoned or the save fails.
    pub fn write<T: serde::Serialize>(&self, generation: u64, state: &T) -> io::Result<bool> {
        let _guard = self
            .lock
            .lock()
            .map_err(|_| io::Error::other("Session writer lock poisoned"))?;
        if !self.is_latest(generation) {
            return Ok(false);
        }
        save(&self.path, state)?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failed_stream_preserves_destination_and_removes_partial_file() {
        use std::io::Write;
        let directory =
            std::env::temp_dir().join(format!("kirin-stream-{}", crate::scratch::unique()));
        fs::create_dir(&directory).unwrap();
        let path = directory.join("cache.json");
        atomic_write(&path, b"original").unwrap();
        let result = atomic_write_with(&path, |file| {
            file.write_all(b"incomplete")?;
            Err(io::Error::other("interrupted"))
        });
        assert!(result.is_err());
        assert_eq!(fs::read(&path).unwrap(), b"original");
        assert_eq!(fs::read_dir(&directory).unwrap().count(), 1);
        atomic_write_with(&path, |file| file.write_all(b"replacement")).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"replacement");
        fs::remove_file(path).unwrap();
        fs::remove_dir(directory).unwrap();
    }

    #[test]
    fn superseded_writes_cannot_replace_the_latest_session() {
        let path =
            std::env::temp_dir().join(format!("kirin-session-{}.json", crate::scratch::unique()));
        let writer = Writer::new(path.clone());
        let old = writer.request();
        let current = writer.request();
        assert!(!writer.write(old, &"old").unwrap());
        assert!(!path.exists());
        assert!(writer.write(current, &"current").unwrap());
        assert!(!writer.write(old, &"old").unwrap());
        assert_eq!(
            serde_json::from_slice::<String>(&fs::read(&path).unwrap()).unwrap(),
            "current"
        );
        fs::remove_file(path).unwrap();
    }
}
