//! Running extensions in the extension host process, `kirin-extension-host`.
//!
//! Each active extension runs in a lazy-resident host process with the process limits of the
//! engine: its own process group, a hard memory cap, and no core file. Kirin answers the calls
//! that the extension makes while it runs, so the program never leaves this process. Cancelling a
//! request stops the host immediately, even for an extension that never makes a host call.
//!
//! To bound memory use and avoid sticky linear memory growth, a warm host is recycled after a run
//! if its resident memory exceeds [`SOFT_MEMORY_RECYCLE`] (256 MiB), and shut down after
//! [`IDLE_TIMEOUT`] (3 minutes) of inactivity.
//!
//! The host keeps compiled components in [`cache`], and Kirin caches validated manifests there
//! keyed by `(component SHA-256, PROTOCOL)` so unchanged `.wasm` files skip spawning a host on
//! later startups.

use crate::engine::{
    memory::MemoryWatch,
    process::{engine_command, terminate},
};
use crate::{Cancellation, paths};
use kirin_engine_protocol::frame;
use kirin_extension_protocol::{
    Call, CallError, Envelope, Failure, Hello, Invocation, Level, Load, Manifest, Message, Outcome,
    PROTOCOL, PanelEvent, Request, Return, TableRow, TableSort, ViewTree, annotations,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    io::{self, BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

/// Most bytes of linear memory an extension may grow to.
const MEMORY: u64 = 1 << 30;

/// Memory cap of the host process: the extension's memory, plus the compiler and the copies of
/// the values that pass through the host.
const PROCESS_MEMORY: u64 = MEMORY + (512 << 20);

/// Resident memory threshold above which an idle host process is recycled after a run.
pub const SOFT_MEMORY_RECYCLE: u64 = 256 << 20;

/// Duration of inactivity after which an idle resident host process is shut down.
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(180);

// Reading a manifest runs only the extension's `manifest`. The limit is generous because the first
// load compiles the component, which takes seconds for one that embeds a language runtime.
const MANIFEST_TIMEOUT: Duration = Duration::from_secs(60);

/// Name of the host executable.
const EXECUTABLE: &str = if cfg!(windows) {
    "kirin-extension-host.exe"
} else {
    "kirin-extension-host"
};

/// Returns the folder from which Kirin loads the extensions that the user installed.
pub fn folder() -> PathBuf {
    paths::data().join("extensions")
}

/// Returns the folder in which the host keeps compiled components and cached manifests.
pub fn cache() -> PathBuf {
    paths::cache().join("extensions")
}

/// Computes the lowercase hex SHA-256 digest of the file at `path`.
///
/// # Errors
///
/// Returns an I/O error if `path` cannot be read.
pub fn sha256_hex(path: &Path) -> io::Result<String> {
    let bytes = std::fs::read(path)?;
    Ok(format!("{:x}", Sha256::digest(&bytes)))
}

/// Reason an extension request failed.
#[derive(Debug)]
pub enum Error {
    /// The host process could not be started. The text is the system's reason.
    Start(String),
    /// The host process exited without a result. The text is its last diagnostic line.
    Crashed(String),
    /// The host wrote frames of another protocol version or malformed frames.
    Protocol(String),
    /// The host reported that the extension failed.
    Failed(Failure),
    /// The host process reached its memory cap.
    Memory,
    /// Reading the manifest did not finish within its time limit.
    TimedOut,
    /// The request was cancelled through its `Cancellation`.
    Cancelled,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Start(reason) => write!(f, "Cannot start the extension host: {reason}"),
            Self::Crashed(reason) => write!(f, "The extension host exited: {reason}"),
            Self::Protocol(reason) => write!(f, "Unreadable extension host output: {reason}"),
            Self::Failed(failure) => write!(f, "{failure:?}"),
            Self::Memory => write!(
                f,
                "The extension stopped at its memory limit of {} MiB",
                PROCESS_MEMORY >> 20
            ),
            Self::TimedOut => f.write_str("The extension did not return its manifest in time"),
            Self::Cancelled => f.write_str("Extension run cancelled"),
        }
    }
}

/// Progress or log line that an extension reports while it runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Report {
    Log {
        level: Level,
        text: String,
    },
    Progress {
        done: u64,
        total: u64,
        message: String,
    },
}

#[derive(Serialize, Deserialize)]
struct CachedManifest {
    protocol: u32,
    manifest: Manifest,
}

struct ResidentProcess {
    child: Child,
    stdin: ChildStdin,
    messages: mpsc::Receiver<Result<Envelope<Message>, Error>>,
    diagnostics: Option<thread::JoinHandle<String>>,
    watch: MemoryWatch,
    next_id: u64,
    last_used: Instant,
}

impl ResidentProcess {
    fn spawn(executable: &Path, component: &Path) -> Result<Self, Error> {
        let mut command = engine_command(executable, Some(PROCESS_MEMORY));
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command
            .spawn()
            .map_err(|e| Error::Start(format!("{}: {e}", executable.display())))?;
        let mut stdin = child.stdin.take().expect("piped stdin");
        let messages = read_messages(child.stdout.take().expect("piped stdout"));
        let diagnostics = Some(log_diagnostics(child.stderr.take().expect("piped stderr")));
        let watch = MemoryWatch::new(child.id());
        // Send the Load frame immediately; if the host already exited (for example on a protocol
        // mismatch), the first receive reports why.
        let _ = frame::write(&mut stdin, &load(component));
        Ok(Self {
            child,
            stdin,
            messages,
            diagnostics,
            watch,
            next_id: 1,
            last_used: Instant::now(),
        })
    }

    fn exchange(
        &mut self,
        request: Request,
        timeout: Option<Duration>,
        cancel: &Cancellation,
        mut answer: impl FnMut(Call) -> Return,
        mut report: impl FnMut(Report),
    ) -> Result<Outcome, Error> {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(1);
        let envelope = Envelope {
            id,
            payload: request,
        };
        let _ = frame::write(&mut self.stdin, &envelope);

        let started = Instant::now();
        loop {
            if cancel.is_cancelled() {
                return Err(Error::Cancelled);
            }
            if timeout.is_some_and(|timeout| started.elapsed() > timeout) {
                return Err(Error::TimedOut);
            }
            if self
                .watch
                .resident()
                .is_some_and(|resident| resident > PROCESS_MEMORY)
            {
                return Err(Error::Memory);
            }
            match self.messages.recv_timeout(Duration::from_millis(10)) {
                Ok(Ok(envelope)) if envelope.id != id => {
                    return Err(Error::Protocol(format!(
                        "expected response for request {id}, got {}",
                        envelope.id
                    )));
                }
                Ok(Ok(Envelope {
                    payload: Message::Call(call),
                    ..
                })) => {
                    let reply = Envelope {
                        id,
                        payload: answer(call),
                    };
                    // A failed write means the host exited, which the next receive reports.
                    let _ = frame::write(&mut self.stdin, &reply);
                }
                Ok(Ok(Envelope {
                    payload: Message::Log { level, text },
                    ..
                })) => report(Report::Log { level, text }),
                Ok(Ok(Envelope {
                    payload:
                        Message::Progress {
                            done,
                            total,
                            message,
                        },
                    ..
                })) => report(Report::Progress {
                    done,
                    total,
                    message,
                }),
                Ok(Ok(Envelope {
                    payload: Message::Done(result),
                    ..
                })) => {
                    self.last_used = Instant::now();
                    return result.map_err(Error::Failed);
                }
                Ok(Err(error)) => return Err(error),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    let status = self.child.wait();
                    let last = self
                        .diagnostics
                        .take()
                        .and_then(|handle| handle.join().ok())
                        .unwrap_or_default();
                    return Err(Error::Crashed(match status {
                        Ok(status) => format!("{status}: {last}"),
                        Err(error) => error.to_string(),
                    }));
                }
            }
        }
    }

    fn exceeds_soft_memory(&mut self) -> bool {
        self.watch
            .resident()
            .is_some_and(|resident| resident > SOFT_MEMORY_RECYCLE)
    }

    fn shutdown(mut self) {
        let _ = frame::write(
            &mut self.stdin,
            &Envelope {
                id: self.next_id,
                payload: Request::Shutdown,
            },
        );
        // Drop triggers terminate + wait if the host did not exit immediately.
        drop(self);
    }
}

impl Drop for ResidentProcess {
    fn drop(&mut self) {
        terminate(&mut self.child);
        let _ = self.child.wait();
    }
}

struct ResidentSlot {
    /// Serializes requests to the single Wasmtime instance of this component.
    process: Mutex<Option<ResidentProcess>>,
    /// Number of open panels pinning this host alive (skips idle reap and soft memory recycle).
    pins: AtomicUsize,
}

impl ResidentSlot {
    fn new() -> Self {
        Self {
            process: Mutex::new(None),
            pins: AtomicUsize::new(0),
        }
    }

    fn is_pinned(&self) -> bool {
        self.pins.load(Ordering::Relaxed) > 0
    }
}

/// Handle to the host executable and its pool of lazy-resident host processes.
///
/// Cloning a `Host` shares the same underlying pool of warm resident processes.
#[derive(Clone)]
pub struct Host {
    executable: PathBuf,
    residents: Arc<Mutex<HashMap<PathBuf, Arc<ResidentSlot>>>>,
}

impl std::fmt::Debug for Host {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Host")
            .field("executable", &self.executable)
            .finish_non_exhaustive()
    }
}

impl Host {
    /// Creates a handle for the host at `executable`.
    pub fn new(executable: impl Into<PathBuf>) -> Self {
        Self {
            executable: executable.into(),
            residents: Arc::default(),
        }
    }

    /// Finds the host executable.
    ///
    /// The search order is:
    ///
    /// 1. The path in the `KIRIN_EXTENSION_HOST` environment variable.
    /// 2. A `kirin-extension-host` executable beside the running executable.
    /// 3. `kirin-extension-host` on the search path.
    pub fn discover() -> Self {
        if let Some(path) = std::env::var_os("KIRIN_EXTENSION_HOST") {
            return Self::new(path);
        }
        if let Ok(path) = std::env::current_exe() {
            let sibling = path.with_file_name(EXECUTABLE);
            if sibling.is_file() {
                return Self::new(sibling);
            }
        }
        Self::new(EXECUTABLE)
    }

    fn slot(&self, component: &Path) -> Arc<ResidentSlot> {
        let mut residents = self.residents.lock().expect("extension host pool lock");
        residents
            .entry(component.to_path_buf())
            .or_insert_with(|| Arc::new(ResidentSlot::new()))
            .clone()
    }

    /// Pins the resident host for `component` alive while a panel is open (RFC 0011).
    ///
    /// Pinned hosts are exempt from idle shutdown and soft memory recycling until every pin is
    /// released with [`Self::unpin`].
    pub fn pin(&self, component: &Path) {
        self.slot(component).pins.fetch_add(1, Ordering::Relaxed);
    }

    /// Releases one open-panel pin for `component`.
    pub fn unpin(&self, component: &Path) {
        let slot = {
            let residents = self.residents.lock().expect("extension host pool lock");
            residents.get(component).cloned()
        };
        if let Some(slot) = slot {
            let _ = slot
                .pins
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                    Some(n.saturating_sub(1))
                });
        }
    }

    /// Returns whether `component` currently has at least one open-panel pin.
    pub fn is_pinned(&self, component: &Path) -> bool {
        let residents = self.residents.lock().expect("extension host pool lock");
        residents.get(component).is_some_and(|slot| slot.is_pinned())
    }

    /// Stops any unpinned resident host processes that have been idle longer than [`IDLE_TIMEOUT`].
    pub fn reap_idle(&self) {
        let slots: Vec<(PathBuf, Arc<ResidentSlot>)> = {
            let residents = self.residents.lock().expect("extension host pool lock");
            residents
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect()
        };
        for (_, slot) in slots {
            if slot.is_pinned() {
                continue;
            }
            if let Ok(mut guard) = slot.process.try_lock()
                && guard
                    .as_ref()
                    .is_some_and(|process| process.last_used.elapsed() >= IDLE_TIMEOUT)
                && let Some(process) = guard.take()
            {
                process.shutdown();
            }
        }
    }

    /// Stops the resident host process for `component`, if one is running.
    pub fn stop(&self, component: &Path) {
        let slot = {
            let mut residents = self.residents.lock().expect("extension host pool lock");
            residents.remove(component)
        };
        if let Some(slot) = slot
            && let Some(process) = slot.process.lock().expect("resident process lock").take()
        {
            process.shutdown();
        }
    }

    /// Stops all warm resident host processes.
    pub fn stop_all(&self) {
        let drained: Vec<_> = {
            let mut residents = self.residents.lock().expect("extension host pool lock");
            residents.drain().collect()
        };
        for (_, slot) in drained {
            if let Some(process) = slot.process.lock().expect("resident process lock").take() {
                process.shutdown();
            }
        }
    }

    /// Loads the extension at `component` and returns its manifest, using the on-disk manifest
    /// cache keyed by `(component SHA-256, PROTOCOL)` when available.
    ///
    /// # Errors
    ///
    /// Returns an [`Error`] if the host cannot load the component or the manifest is malformed.
    pub fn manifest(&self, component: &Path, cancel: &Cancellation) -> Result<Manifest, Error> {
        self.manifest_with_cache(component, cancel, true)
    }

    /// Loads the extension at `component` and returns its manifest without reading the on-disk
    /// manifest cache (used when reloading an extension).
    ///
    /// # Errors
    ///
    /// Returns an [`Error`] if the host cannot load the component or the manifest is malformed.
    pub fn manifest_uncached(
        &self,
        component: &Path,
        cancel: &Cancellation,
    ) -> Result<Manifest, Error> {
        self.manifest_with_cache(component, cancel, false)
    }

    fn manifest_with_cache(
        &self,
        component: &Path,
        cancel: &Cancellation,
        use_cache: bool,
    ) -> Result<Manifest, Error> {
        let digest = sha256_hex(component).ok();
        if use_cache
            && let Some(ref digest) = digest
            && let Some(cached) = read_manifest_cache(digest)
        {
            return Ok(cached);
        }

        // Manifest discovery uses a short-lived host process so startup discovery never leaves
        // idle hosts resident for extensions the user has not invoked.
        let mut process = ResidentProcess::spawn(&self.executable, component)?;
        let answer = |_: Call| {
            Return::Annotations(annotations::Return::Edited(Err(CallError::Invalid(
                "no program".into(),
            ))))
        };
        let outcome = process.exchange(
            Request::Manifest,
            Some(MANIFEST_TIMEOUT),
            cancel,
            answer,
            |_| {},
        );
        process.shutdown();
        match outcome? {
            Outcome::Manifest(manifest) => {
                if let Some(ref digest) = digest {
                    write_manifest_cache(digest, &manifest);
                }
                Ok(manifest)
            }
            other => Err(Error::Protocol(format!(
                "unexpected outcome for a manifest: {other:?}"
            ))),
        }
    }

    /// Sends one `request` to the lazy-resident host process for `component`, spawning it lazily
    /// on first use and serializing concurrent requests on the same component.
    ///
    /// # Errors
    ///
    /// Returns an [`Error`] if the host fails, traps, crashes, or is cancelled.
    pub fn request(
        &self,
        component: &Path,
        request: Request,
        cancel: &Cancellation,
        answer: impl FnMut(Call) -> Return,
        report: impl FnMut(Report),
    ) -> Result<Outcome, Error> {
        self.reap_idle();
        let slot = self.slot(component);
        let mut guard = slot.process.lock().expect("resident process lock");
        let mut process = match guard.take() {
            Some(existing) => existing,
            None => ResidentProcess::spawn(&self.executable, component)?,
        };

        let result = process.exchange(request, None, cancel, answer, report);

        let keep_warm = match &result {
            Ok(_) | Err(Error::Failed(Failure::Command(_))) => {
                slot.is_pinned() || !process.exceeds_soft_memory()
            }
            Err(_) => false,
        };
        if keep_warm {
            *guard = Some(process);
        } else {
            process.shutdown();
        }
        result
    }

    /// Runs `command` of the extension at `component` and returns its message for the user.
    ///
    /// Reuses a warm lazy-resident host process for `component` when available, starting one
    /// lazily on first use. `answer` answers every call the extension makes, and `report`
    /// receives its log lines and progress. Both run on the calling thread.
    ///
    /// # Errors
    ///
    /// Returns an [`Error`] if the extension fails or the command returns an error.
    pub fn run(
        &self,
        component: &Path,
        command: &str,
        invocation: Invocation,
        cancel: &Cancellation,
        answer: impl FnMut(Call) -> Return,
        report: impl FnMut(Report),
    ) -> Result<Option<String>, Error> {
        match self.request(
            component,
            Request::Run {
                command: command.to_owned(),
                invocation,
            },
            cancel,
            answer,
            report,
        )? {
            Outcome::Ran(message) => Ok(message),
            other => Err(Error::Protocol(format!(
                "unexpected outcome for a run: {other:?}"
            ))),
        }
    }

    /// Opens panel `panel` of the extension at `component` with its opaque saved session state.
    ///
    /// # Errors
    ///
    /// Returns an [`Error`] if the host or panel handler fails.
    pub fn open_panel(
        &self,
        component: &Path,
        panel: &str,
        state: Option<String>,
        cancel: &Cancellation,
        answer: impl FnMut(Call) -> Return,
        report: impl FnMut(Report),
    ) -> Result<ViewTree, Error> {
        match self.request(
            component,
            Request::OpenPanel {
                panel: panel.to_owned(),
                state,
            },
            cancel,
            answer,
            report,
        )? {
            Outcome::PanelTree(tree) => Ok(tree),
            other => Err(Error::Protocol(format!(
                "unexpected outcome for open-panel: {other:?}"
            ))),
        }
    }

    /// Delivers `event` to open panel `panel` of the extension at `component`.
    ///
    /// # Errors
    ///
    /// Returns an [`Error`] if the host or panel handler fails.
    pub fn panel_event(
        &self,
        component: &Path,
        panel: &str,
        event: PanelEvent,
        cancel: &Cancellation,
        answer: impl FnMut(Call) -> Return,
        report: impl FnMut(Report),
    ) -> Result<ViewTree, Error> {
        match self.request(
            component,
            Request::PanelEvent {
                panel: panel.to_owned(),
                event,
            },
            cancel,
            answer,
            report,
        )? {
            Outcome::PanelTree(tree) => Ok(tree),
            other => Err(Error::Protocol(format!(
                "unexpected outcome for panel-event: {other:?}"
            ))),
        }
    }

    /// Requests virtualized rows `[start, start + count)` for table `key` in panel `panel`.
    ///
    /// # Errors
    ///
    /// Returns an [`Error`] if the host fails.
    pub fn panel_rows(
        &self,
        component: &Path,
        panel: &str,
        key: &str,
        start: u32,
        count: u32,
        sort: Option<TableSort>,
        cancel: &Cancellation,
        answer: impl FnMut(Call) -> Return,
        report: impl FnMut(Report),
    ) -> Result<Vec<TableRow>, Error> {
        match self.request(
            component,
            Request::PanelRows {
                panel: panel.to_owned(),
                key: key.to_owned(),
                start,
                count,
                sort,
            },
            cancel,
            answer,
            report,
        )? {
            Outcome::PanelRows(rows) => Ok(rows),
            other => Err(Error::Protocol(format!(
                "unexpected outcome for panel-rows: {other:?}"
            ))),
        }
    }

    /// Asks panel `panel` for its opaque session state string.
    ///
    /// # Errors
    ///
    /// Returns an [`Error`] if the host fails.
    pub fn save_panel(
        &self,
        component: &Path,
        panel: &str,
        cancel: &Cancellation,
        answer: impl FnMut(Call) -> Return,
        report: impl FnMut(Report),
    ) -> Result<Option<String>, Error> {
        match self.request(
            component,
            Request::SavePanel {
                panel: panel.to_owned(),
            },
            cancel,
            answer,
            report,
        )? {
            Outcome::PanelState(state) => Ok(state),
            other => Err(Error::Protocol(format!(
                "unexpected outcome for save-panel: {other:?}"
            ))),
        }
    }

    /// Notifies the extension that panel `panel` closed.
    ///
    /// # Errors
    ///
    /// Returns an [`Error`] if the host fails.
    pub fn close_panel(
        &self,
        component: &Path,
        panel: &str,
        cancel: &Cancellation,
        answer: impl FnMut(Call) -> Return,
        report: impl FnMut(Report),
    ) -> Result<(), Error> {
        match self.request(
            component,
            Request::ClosePanel {
                panel: panel.to_owned(),
            },
            cancel,
            answer,
            report,
        )? {
            Outcome::PanelClosed => Ok(()),
            other => Err(Error::Protocol(format!(
                "unexpected outcome for close-panel: {other:?}"
            ))),
        }
    }
}

fn load(component: &Path) -> Load {
    Load {
        component: component.to_owned(),
        cache: cache(),
        memory: MEMORY,
    }
}

fn manifest_cache_path(digest: &str) -> PathBuf {
    cache().join(format!("{digest}.manifest.json"))
}

fn read_manifest_cache(digest: &str) -> Option<Manifest> {
    let bytes = std::fs::read(manifest_cache_path(digest)).ok()?;
    let cached: CachedManifest = serde_json::from_slice(&bytes).ok()?;
    (cached.protocol == PROTOCOL).then_some(cached.manifest)
}

fn write_manifest_cache(digest: &str, manifest: &Manifest) {
    let path = manifest_cache_path(digest);
    let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
    let cached = CachedManifest {
        protocol: PROTOCOL,
        manifest: manifest.clone(),
    };
    let written = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| {
            serde_json::to_vec(&cached).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
        })
        .and_then(|bytes| std::fs::write(&temporary, bytes))
        .and_then(|()| std::fs::rename(&temporary, &path));
    if written.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
}

// Reads the host's frames on a thread of its own, so the run loop can watch for cancellation and
// memory between them. The channel closes when the host closes its output.
fn read_messages(
    stdout: std::process::ChildStdout,
) -> mpsc::Receiver<Result<Envelope<Message>, Error>> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut stdout = BufReader::new(stdout);
        match frame::read::<Hello>(&mut stdout) {
            Ok(Some(hello)) if hello.protocol == PROTOCOL => {}
            Ok(Some(hello)) => {
                let _ = sender.send(Err(Error::Protocol(format!(
                    "the host speaks protocol {}, and Kirin speaks {PROTOCOL}",
                    hello.protocol
                ))));
                return;
            }
            Ok(None) => return,
            Err(error) => {
                let _ = sender.send(Err(Error::Protocol(error.to_string())));
                return;
            }
        }
        loop {
            match frame::read::<Envelope<Message>>(&mut stdout) {
                Ok(Some(message)) => {
                    if sender.send(Ok(message)).is_err() {
                        return;
                    }
                }
                Ok(None) => return,
                Err(error) => {
                    let _ = sender.send(Err(Error::Protocol(error.to_string())));
                    return;
                }
            }
        }
    });
    receiver
}

// Writes the host's diagnostics, including what the extension prints, to the log as they arrive.
// The thread returns the last line, which explains a crash.
fn log_diagnostics(stderr: std::process::ChildStderr) -> thread::JoinHandle<String> {
    thread::spawn(move || {
        let mut last = String::new();
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            log::info!(target: "kirin::extension", "{line}");
            last = line;
        }
        last
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pin_and_unpin_track_open_panel_count() {
        let host = Host::new("kirin-extension-host");
        let path = Path::new("/tmp/example.wasm");
        assert!(!host.is_pinned(path));
        host.pin(path);
        host.pin(path);
        assert!(host.is_pinned(path));
        host.unpin(path);
        assert!(host.is_pinned(path));
        host.unpin(path);
        assert!(!host.is_pinned(path));
        // Extra unpin saturates at 0 without underflow.
        host.unpin(path);
        assert!(!host.is_pinned(path));
    }
}
