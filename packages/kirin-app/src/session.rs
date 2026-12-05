//! Saves and restores open windows, panel layouts, and workspace state.
use std::{fs, io, path::Path};

pub fn save<T: serde::Serialize>(path: &Path, state: &T) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    atomic_write(path, &serde_json::to_vec_pretty(state)?)
}

pub(crate) fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    atomic_write_with(path, |file| file.write_all(bytes))
}

/// Publish only after the entire stream has been written and synchronized.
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

/// Serializes background saves and rejects superseded requests. A final request on
/// shutdown can wait behind an in-flight write without an older write replacing it.
pub struct Writer {
    path: std::path::PathBuf,
    generation: std::sync::atomic::AtomicU64,
    lock: std::sync::Mutex<()>,
}
impl Writer {
    pub fn new(path: std::path::PathBuf) -> Self {
        Self {
            path,
            generation: std::sync::atomic::AtomicU64::new(0),
            lock: std::sync::Mutex::new(()),
        }
    }
    pub fn request(&self) -> u64 {
        self.generation
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            + 1
    }
    pub fn write<T: serde::Serialize>(&self, generation: u64, state: &T) -> io::Result<bool> {
        let _guard = self
            .lock
            .lock()
            .map_err(|_| io::Error::other("Session writer lock poisoned"))?;
        if generation != self.generation.load(std::sync::atomic::Ordering::SeqCst) {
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
