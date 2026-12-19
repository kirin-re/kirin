//! One-off engine queries.
//!
//! Each one-off query runs under a time limit, an output limit, a memory cap, and cancellation.
//!
//! A query is one frame on the engine's standard input. The engine answers with its [`Hello`] and
//! one reply frame, then exits. Every function here blocks until the engine exits, so callers run
//! them on worker threads.

use super::{
    gate::{Permit, acquire, acquire_slot},
    memory::{MemoryWatch, exhausted_memory, record_peak},
};
use crate::{Error, Result};
use kirin_engine_protocol::{Query, Reply, frame};

use std::{
    io::Read,
    path::Path,
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

/// Shared flag for stopping running engine work.
///
/// All clones refer to the same flag. Cancelled runs return `Error::Cancelled`.
#[derive(Clone, Default)]
pub struct Cancellation(Arc<AtomicBool>);

impl Cancellation {
    /// Requests cancellation of every run sharing a clone of this flag.
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    /// Returns `true` if cancellation was requested.
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

const OUTPUT_LIMIT: u64 = 64 * 1024 * 1024;

// A string inventory scales with its input and cannot be read in chunks like a code window.
// The strings in a large Rust program can total several times the program's size.
const STRINGS_OUTPUT_LIMIT: u64 = 1024 * 1024 * 1024;

// Reads at most `limit` bytes of `stream`. Sets `overflow` if the stream contains more.
fn drain(mut stream: impl Read, limit: u64, overflow: Arc<AtomicBool>) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    stream.by_ref().take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        overflow.store(true, Ordering::Relaxed);
    }
    Ok(bytes)
}

/// Runs `query` in a one-off engine process and returns the engine's answer.
///
/// If `background` is true, the run waits for a background engine slot and runs at a lower
/// priority.
///
/// # Errors
///
/// - `Error::Cancelled` if the run is cancelled.
/// - `Error::Memory` if the engine reaches its memory cap.
/// - `Error::TimedOut` or `Error::OutputLimit` if the run exceeds its time or output limit.
/// - `Error::Engine` with the engine's message if the engine fails.
/// - `Error::Unsupported` if the engine uses another protocol.
pub(crate) fn query(
    executable: &Path,
    query: &Query,
    cancel: &Cancellation,
    timeout: Duration,
    background: bool,
) -> Result<Reply> {
    let output_limit = match query {
        Query::Strings { .. } => STRINGS_OUTPUT_LIMIT,
        _ => OUTPUT_LIMIT,
    };
    let input = frame::encode(query);
    let run = |permit| run(executable, &input, output_limit, cancel, timeout, permit);
    let permit = acquire(cancel, background)?;
    let shared = permit.shared;
    let result = match run(permit) {
        // A background engine that exceeded its share of the budget runs again alone under the
        // whole budget.
        Err(Error::Memory { .. }) if shared => run(acquire_slot(cancel, true, true)?),
        result => result,
    };
    log_outcome(query, &result);
    reply(result?)
}

// Reads the reply of a finished run.
fn reply(output: std::process::Output) -> Result<Reply> {
    let mut stdout = output.stdout.as_slice();
    let failed = || {
        let errors = String::from_utf8_lossy(&output.stderr);
        Error::Engine(format!(
            "The engine exited with {}: {}",
            output.status,
            errors.trim().lines().last().unwrap_or_default()
        ))
    };
    super::greeted(&mut stdout).map_err(|error| match error {
        Error::Protocol(_) if !output.status.success() => failed(),
        error => error,
    })?;
    match frame::read::<std::result::Result<Reply, kirin_engine_protocol::Failure>>(&mut stdout) {
        Ok(Some(Ok(reply))) => Ok(reply),
        Ok(Some(Err(failure))) => Err(super::failure(failure, None)),
        Ok(None) | Err(_) if !output.status.success() => Err(failed()),
        Ok(None) => Err(Error::Protocol("The engine exited without a reply".into())),
        Err(error) => Err(Error::Protocol(format!("Unreadable engine reply: {error}"))),
    }
}

/// Passes the custom SLEIGH specification folder to an engine process.
///
/// Leaves an existing `KIRIN_SPECS_DIRS` environment variable untouched so CLI and test overrides
/// continue to work.
pub(crate) fn apply_sleigh_folder(command: &mut Command) {
    if std::env::var_os("KIRIN_SPECS_DIRS").is_some_and(|value| !value.is_empty()) {
        return;
    }
    let folder = crate::paths::data().join("sleigh");
    command.env("KIRIN_SPECS_DIRS", folder);
}

/// Creates an engine command in its own process group with a memory backstop and no core file.
///
/// On Windows, the engine is started without a console window.
///
/// `limit` is the memory cap of the engine. The resident-memory watchdog enforces the cap on every
/// platform. On Unix other than macOS, a data rlimit 50% above the cap backs the watchdog up.
///
/// No data rlimit is set on macOS. Its allocator maps memory that `RLIMIT_DATA` does not count, and
/// setting the limit there makes every capped start fail with `EINVAL`.
pub(crate) fn engine_command(executable: &Path, limit: Option<u64>) -> Command {
    let mut command = Command::new(executable);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
        unsafe {
            // Only async-signal-safe calls are allowed between fork and exec.
            command.pre_exec(move || {
                #[cfg(not(target_os = "macos"))]
                if let Some(limit) = limit {
                    let backstop = limit.saturating_add(limit / 2);
                    let data = libc::rlimit {
                        rlim_cur: backstop as libc::rlim_t,
                        rlim_max: backstop as libc::rlim_t,
                    };
                    if libc::setrlimit(libc::RLIMIT_DATA, &data) != 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                }

                // An aborting engine must not write a core the size of its heap.
                let core = libc::rlimit {
                    rlim_cur: 0,
                    rlim_max: 0,
                };
                libc::setrlimit(libc::RLIMIT_CORE, &core);
                Ok(())
            });
        }
    }

    #[cfg(any(not(unix), target_os = "macos"))]
    let _ = limit;
    command
}

// Background engines run at a lower scheduling priority so that the interface and foreground
// engines keep their cores while several engines decode at once.
fn yield_to_foreground(command: &mut Command) {
    #[cfg(unix)]
    unsafe {
        use std::os::unix::process::CommandExt;

        // Only async-signal-safe calls are allowed between fork and exec.
        command.pre_exec(|| {
            libc::setpriority(
                libc::PRIO_PROCESS,
                0,
                kirin_engine_protocol::BACKGROUND_NICENESS,
            );
            Ok(())
        });
    }

    #[cfg(not(unix))]
    let _ = command;
}

/// Lowers the calling thread's scheduling priority to match background engines.
///
/// Only Linux supports per-thread priority, because it schedules threads individually. On other
/// platforms, this is a no-op.
pub fn yield_thread_to_foreground() {
    #[cfg(target_os = "linux")]
    unsafe {
        libc::setpriority(
            libc::PRIO_PROCESS,
            libc::gettid() as libc::id_t,
            kirin_engine_protocol::BACKGROUND_NICENESS,
        );
    }
}

// Logs engine runs that went wrong in a way worth knowing later.
//
// These are runs stopped for memory or time, runs with too much output, and runs killed by a signal
// (usually a crash). Ordinary failures are left to the callers.
fn log_outcome(query: &Query, result: &Result<std::process::Output>) {
    let command = match query {
        Query::Discover { .. } => "discovery",
        Query::Strings { .. } => "strings",
        Query::Demangle { .. } => "demangling",
        Query::SvdRegisters { .. } => "SVD registers",
        Query::ArchiveMembers { .. } => "archive members",
        Query::Targets => "raw-image targets",
    };
    match result {
        Err(
            error
            @ (Error::Memory { .. } | Error::Engine(_) | Error::TimedOut | Error::OutputLimit),
        ) => log::warn!(target: "kirin::engine", "Engine {command}: {error}"),
        Ok(output) => {
            #[cfg(not(unix))]
            let _ = output;
            #[cfg(unix)]
            if let Some(signal) = std::os::unix::process::ExitStatusExt::signal(&output.status) {
                let errors = String::from_utf8_lossy(&output.stderr);
                log::warn!(
                    target: "kirin::engine",
                    "Engine {command} was killed by signal {signal}: {}",
                    errors.trim().lines().last().unwrap_or_default()
                );
            }
        }
        Err(_) => {}
    }
}

// Runs the engine with `input` on its standard input under `permit` and collects its output.
fn run(
    executable: &Path,
    input: &[u8],
    output_limit: u64,
    cancel: &Cancellation,
    timeout: Duration,
    permit: Permit,
) -> Result<std::process::Output> {
    let limit = permit.limit;
    let background = permit.background;
    let mut command = engine_command(executable, limit);
    apply_sleigh_folder(&mut command);
    if background {
        yield_to_foreground(&mut command);
    }
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command
        .spawn()
        .map_err(|e| Error::Engine(format!("Cannot start {}: {e}", executable.display())))?;

    // Input is written from a separate thread, so an engine that answers while reading cannot
    // fill its output pipe while this thread waits to write. Dropping the pipe ends the input.
    let mut stdin = child.stdin.take().expect("piped stdin");
    let input = input.to_vec();
    thread::spawn(move || {
        use std::io::Write;
        // A failed write means that the engine exited before reading its query. The exit status,
        // which the run loop collects, shows why.
        let _ = stdin.write_all(&input);
    });
    let overflow = Arc::new(AtomicBool::new(false));
    let out = child.stdout.take().expect("piped stdout");
    let err = child.stderr.take().expect("piped stderr");
    let stdout_flag = overflow.clone();
    let stderr_flag = overflow.clone();
    let stdout = thread::spawn(move || drain(out, output_limit, stdout_flag));
    let stderr = thread::spawn(move || drain(err, OUTPUT_LIMIT, stderr_flag));
    let started = Instant::now();

    // Background engines are measured even when uncapped, because how many run at once
    // depends on how much memory they use.
    let mut watch = (limit.is_some() || background).then(|| MemoryWatch::new(child.id()));
    let mut peak = 0;
    let status = loop {
        if let Some(watch) = watch.as_mut()
            && let Some(resident) = watch.resident()
        {
            peak = peak.max(resident);
            if let Some(limit) = limit
                && resident > limit
            {
                terminate(&mut child);
                let _ = child.wait();
                if background {
                    record_peak(limit);
                }
                break Err(Error::Memory { limit: Some(limit) });
            }
        }
        if cancel.is_cancelled() || overflow.load(Ordering::Relaxed) || started.elapsed() > timeout
        {
            terminate(&mut child);
            let _ = child.wait();
            break Err(if cancel.is_cancelled() {
                Error::Cancelled
            } else if overflow.load(Ordering::Relaxed) {
                Error::OutputLimit
            } else {
                Error::TimedOut
            });
        }
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) => thread::sleep(Duration::from_millis(10)),
            Err(error) => {
                terminate(&mut child);
                let _ = child.wait();
                break Err(Error::Engine(error.to_string()));
            }
        }
    };
    let output = stdout
        .join()
        .map_err(|_| Error::Engine("Output reader failed".into()))??;
    let errors = stderr
        .join()
        .map_err(|_| Error::Engine("Diagnostic reader failed".into()))??;
    let status = status?;

    if let Some(limit) = limit
        && !status.success()
        && exhausted_memory(&errors)
    {
        if background {
            record_peak(limit);
        }
        return Err(Error::Memory { limit: Some(limit) });
    }

    if background && peak > 0 {
        record_peak(peak);
    }
    drop(permit);

    if overflow.load(Ordering::Relaxed) {
        return Err(Error::OutputLimit);
    }
    Ok(std::process::Output {
        status,
        stdout: output,
        stderr: errors,
    })
}

/// Kills `child`, along with its process group on Unix.
pub(crate) fn terminate(child: &mut std::process::Child) {
    #[cfg(unix)]
    {
        // The child leads a new process group. Its descendants must not keep the output pipes open.
        unsafe {
            libc::kill(-(child.id() as i32), libc::SIGKILL);
        }
    }
    let _ = child.kill();
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::engine::memory::{MINIMUM_LIMIT, MemoryPolicy, memory_limit, set_memory_policy};

    // Returns an executable shell script that runs `body` in place of the engine.
    fn script(directory: &tempfile::TempDir, body: &str) -> std::path::PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = directory.path().join("engine");
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn run_script(
        path: &Path,
        cancel: &Cancellation,
        timeout: Duration,
    ) -> Result<std::process::Output> {
        run(
            path,
            &[],
            OUTPUT_LIMIT,
            cancel,
            timeout,
            acquire(cancel, false)?,
        )
    }

    #[test]
    fn cancellation_reaps_a_running_process_and_its_descendants() {
        let directory = tempfile::tempdir().unwrap();
        let engine = script(&directory, "sleep 20 & wait");
        let cancel = Cancellation::default();
        let request = cancel.clone();
        let start = Instant::now();
        let worker = thread::spawn(move || run_script(&engine, &request, Duration::from_secs(30)));
        thread::sleep(Duration::from_millis(100));
        cancel.cancel();
        assert!(matches!(worker.join().unwrap(), Err(Error::Cancelled)));
        assert!(start.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn the_memory_cap_applies_to_engines_and_reports_exhaustion() {
        let directory = tempfile::tempdir().unwrap();
        let cancel = Cancellation::default();
        set_memory_policy(MemoryPolicy::Limit(MINIMUM_LIMIT));
        assert_eq!(memory_limit(), Some(MINIMUM_LIMIT));
        let limits = script(&directory, "ulimit -d; ulimit -c");
        let output = run_script(&limits, &cancel, Duration::from_secs(5)).unwrap();

        // Checks the core file limit and the data backstop, which is 50% above the cap. macOS has
        // no data backstop.
        let limits = String::from_utf8_lossy(&output.stdout);
        if cfg!(target_os = "macos") {
            assert!(limits.ends_with("\n0\n"), "{limits}");
        } else {
            assert_eq!(limits, format!("{}\n0\n", MINIMUM_LIMIT / 2048 * 3));
        }

        // The watchdog, not the backstop, stops a process whose resident memory is above the cap.
        // The 20-second bound below leaves room for a slow Python start on a busy CI runner.
        if Path::new("/usr/bin/python3").exists() {
            let started = Instant::now();
            let resident = script(
                &directory,
                "exec /usr/bin/python3 -c 'import time; b = bytearray(300 << 20); time.sleep(60)'",
            );
            let watched = run_script(&resident, &cancel, Duration::from_secs(120));
            assert!(matches!(watched, Err(Error::Memory { .. })), "{watched:?}");
            assert!(started.elapsed() < Duration::from_secs(20));
        }
        let aborted = script(
            &directory,
            "echo 'memory allocation of 8 bytes failed' >&2; exit 134",
        );
        let exhausted = run_script(&aborted, &cancel, Duration::from_secs(5));
        assert!(matches!(
            exhausted,
            Err(Error::Memory {
                limit: Some(MINIMUM_LIMIT)
            })
        ));

        set_memory_policy(MemoryPolicy::Automatic);
        assert!(memory_limit().is_some_and(|limit| limit >= 512 << 20));
    }
}
