//! Running extensions in the extension host process, `kirin-extension-host`.
//!
//! Every request starts a new host process with the process limits of the engine: its own
//! process group, a memory cap, and no core file. Kirin answers the calls that the extension makes
//! while it runs, so the program never leaves this process. Cancelling a request stops the host,
//! which makes cancellation immediate even for an extension that never makes a host call.
//!
//! The host keeps compiled components in [`cache`]. The first request on a component compiles it,
//! and later requests load the compiled code.

use crate::engine::{
    memory::MemoryWatch,
    process::{engine_command, terminate},
};
use crate::{Cancellation, paths};
use kirin_engine_protocol::frame;
use kirin_extension_protocol::{
    Call, CallError, Failure, Hello, Invocation, Level, Load, Manifest, Message, Outcome, PROTOCOL,
    Request, Return,
};
use std::{
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::Stdio,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

/// Most bytes of linear memory an extension may grow to.
const MEMORY: u64 = 1 << 30;

/// Memory cap of the host process: the extension's memory, plus the compiler and the copies of
/// the values that pass through the host.
const PROCESS_MEMORY: u64 = MEMORY + (512 << 20);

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

/// Returns the folder in which the host keeps compiled components.
pub fn cache() -> PathBuf {
    paths::cache().join("extensions")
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

/// Handle to the host executable through which every extension request runs.
#[derive(Clone, Debug)]
pub struct Host {
    executable: PathBuf,
}

impl Host {
    /// Creates a handle for the host at `executable`.
    pub fn new(executable: impl Into<PathBuf>) -> Self {
        Self {
            executable: executable.into(),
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

    /// Loads the extension at `component` and returns its manifest.
    ///
    /// # Errors
    ///
    /// Returns an [`Error`] if the host cannot load the component or the manifest is malformed.
    pub fn manifest(&self, component: &Path, cancel: &Cancellation) -> Result<Manifest, Error> {
        let request = Request::Manifest(load(component));
        // The host refuses calls while it reads a manifest, so only a host that misbehaves sends
        // one. An answer of the wrong kind makes the host trap the extension.
        let answer = |_: Call| Return::Edited(Err(CallError::Invalid("no program".into())));
        match self.exchange(&request, Some(MANIFEST_TIMEOUT), cancel, answer, |_| {})? {
            Outcome::Manifest(manifest) => Ok(manifest),
            Outcome::Ran(_) => Err(Error::Protocol("a run outcome for a manifest".into())),
        }
    }

    /// Runs `command` of the extension at `component` and returns its message for the user.
    ///
    /// `answer` answers every call the extension makes, and `report` receives its log lines and
    /// progress. Both run on the calling thread. The run has no time limit, because extensions
    /// can do long analyses, so the caller offers cancellation instead.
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
        let request = Request::Run {
            load: load(component),
            command: command.to_owned(),
            invocation,
        };
        match self.exchange(&request, None, cancel, answer, report)? {
            Outcome::Ran(message) => Ok(message),
            Outcome::Manifest(_) => Err(Error::Protocol("a manifest for a run".into())),
        }
    }

    // Runs `request` in a new host process and serves its calls until it is done.
    fn exchange(
        &self,
        request: &Request,
        timeout: Option<Duration>,
        cancel: &Cancellation,
        mut answer: impl FnMut(Call) -> Return,
        mut report: impl FnMut(Report),
    ) -> Result<Outcome, Error> {
        let mut command = engine_command(&self.executable, Some(PROCESS_MEMORY));
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command
            .spawn()
            .map_err(|e| Error::Start(format!("{}: {e}", self.executable.display())))?;
        let mut stdin = child.stdin.take().expect("piped stdin");
        let messages = read_messages(child.stdout.take().expect("piped stdout"));
        let diagnostics = log_diagnostics(child.stderr.take().expect("piped stderr"));
        // A failed write means that the host exited at once. The loop reports how.
        let _ = frame::write(&mut stdin, request);

        let started = Instant::now();
        let mut watch = MemoryWatch::new(child.id());
        let stop = |child: &mut std::process::Child, error: Error| {
            terminate(child);
            let _ = child.wait();
            Err(error)
        };
        loop {
            if cancel.is_cancelled() {
                return stop(&mut child, Error::Cancelled);
            }
            if timeout.is_some_and(|timeout| started.elapsed() > timeout) {
                return stop(&mut child, Error::TimedOut);
            }
            if watch
                .resident()
                .is_some_and(|resident| resident > PROCESS_MEMORY)
            {
                return stop(&mut child, Error::Memory);
            }
            match messages.recv_timeout(Duration::from_millis(10)) {
                Ok(Ok(Message::Call(call))) => {
                    // A failed write means that the host exited, which the next receive reports.
                    let _ = frame::write(&mut stdin, &answer(call));
                }
                Ok(Ok(Message::Log { level, text })) => report(Report::Log { level, text }),
                Ok(Ok(Message::Progress {
                    done,
                    total,
                    message,
                })) => report(Report::Progress {
                    done,
                    total,
                    message,
                }),
                Ok(Ok(Message::Done(result))) => {
                    let _ = child.wait();
                    return result.map_err(Error::Failed);
                }
                Ok(Err(error)) => return stop(&mut child, error),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    let status = child.wait();
                    let last = diagnostics.join().unwrap_or_default();
                    return Err(Error::Crashed(match status {
                        Ok(status) => format!("{status}: {last}"),
                        Err(error) => error.to_string(),
                    }));
                }
            }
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

// Reads the host's frames on a thread of its own, so the run loop can watch for cancellation and
// memory between them. The channel closes when the host closes its output.
fn read_messages(stdout: std::process::ChildStdout) -> mpsc::Receiver<Result<Message, Error>> {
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
            match frame::read::<Message>(&mut stdout) {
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
