//! Runs Kuna processes with a time limit, an output limit, a memory cap and cancellation.
//!
//! Every function here blocks until the engine exits, so callers run them on worker threads.

use super::{
    gate::{Permit, acquire, acquire_slot},
    memory::{MemoryWatch, exhausted_memory, record_peak},
};
use crate::{Error, Result};

use std::{
    ffi::OsStr,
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

/// Shared flag that asks running engine work to stop.
///
/// Clones share the same flag. Cancelled runs return `Error::Cancelled`.
#[derive(Clone, Default)]
pub struct Cancellation(Arc<AtomicBool>);

impl Cancellation {
    /// Requests cancellation of every run that holds a clone of this flag.
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    /// Returns `true` if cancellation was requested.
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

const OUTPUT_LIMIT: u64 = 64 * 1024 * 1024;

// A string inventory grows with its input and cannot be read in parts the way a decoding
// window is (`decode::window::split_listing`). A large Rust program prints several times
// its own size.
const STRINGS_OUTPUT_LIMIT: u64 = 1024 * 1024 * 1024;

/// Error message for a run stopped for taking longer than its time limit.
pub(crate) const TIMED_OUT: &str = "Kuna query timed out";

/// Error message for a run whose output passed its size limit.
pub(crate) const OUTPUT_OVERFLOW: &str = "Kuna output exceeded the query limit";

// Returns how many bytes a run of the engine with `args` may print.
fn output_limit(args: &[&OsStr]) -> u64 {
    if args.first().is_some_and(|command| *command == "strings") {
        STRINGS_OUTPUT_LIMIT
    } else {
        OUTPUT_LIMIT
    }
}

fn drain(mut stream: impl Read, limit: u64, overflow: Arc<AtomicBool>) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    stream.by_ref().take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        overflow.store(true, Ordering::Relaxed);
    }
    Ok(bytes)
}

pub(crate) fn run(
    executable: &Path,
    args: &[&OsStr],
    cancel: &Cancellation,
    timeout: Duration,
) -> Result<Vec<u8>> {
    let output = run_output(executable, args, cancel, timeout)?;
    checked_output(output)
}

pub(crate) fn checked_output(output: std::process::Output) -> Result<Vec<u8>> {
    if !output.status.success() {
        return Err(Error::Engine(format!(
            "Kuna exited with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }

    Ok(output.stdout)
}

pub(crate) fn run_output(
    executable: &Path,
    args: &[&OsStr],
    cancel: &Cancellation,
    timeout: Duration,
) -> Result<std::process::Output> {
    run_output_with_priority(executable, args, cancel, timeout, false)
}

/// Creates an engine command in its own process group, with a memory backstop and no core file.
///
/// On Windows the engine gets no console window, since Kirin itself has none to share.
///
/// `limit` is the memory cap the engine runs under. The resident-memory watchdog enforces
/// the cap on every platform. On Unix other than macOS, a data rlimit 50% above the cap
/// backs the watchdog up.
///
/// macOS gets no data rlimit. Its allocator maps memory that `RLIMIT_DATA` does not count,
/// and setting the limit there fails every capped start with `EINVAL`.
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
            // Only async-signal-safe calls between fork and exec.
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

// Background engines run at a lower scheduling priority, so the interface and foreground
// engines keep their cores while several engines decode at once.
fn yield_to_foreground(command: &mut Command) {
    #[cfg(unix)]
    unsafe {
        use std::os::unix::process::CommandExt;

        // Only async-signal-safe calls between fork and exec.
        command.pre_exec(|| {
            libc::setpriority(libc::PRIO_PROCESS, 0, BACKGROUND_NICENESS);
            Ok(())
        });
    }

    #[cfg(not(unix))]
    let _ = command;
}

/// Lowers the scheduling priority of the calling thread to that of background engines.
///
/// This only has an effect on Linux, which schedules threads individually.
pub fn yield_thread_to_foreground() {
    #[cfg(target_os = "linux")]
    unsafe {
        libc::setpriority(
            libc::PRIO_PROCESS,
            libc::gettid() as libc::id_t,
            BACKGROUND_NICENESS,
        );
    }
}

#[cfg(unix)]
const BACKGROUND_NICENESS: libc::c_int = 10;

pub(crate) fn run_output_with_priority(
    executable: &Path,
    args: &[&OsStr],
    cancel: &Cancellation,
    timeout: Duration,
    background: bool,
) -> Result<std::process::Output> {
    if crate::kuna::server::decodes()
        && args
            .first()
            .is_some_and(|command| *command == "raw-pcode" || *command == "disassemble")
        && let Some(result) = crate::kuna::server::decode(
            executable,
            args,
            cancel,
            timeout,
            background,
            output_limit(args),
        )
    {
        log_outcome(args, &result);
        return result;
    }
    let permit = acquire(cancel, background)?;
    let shared = permit.shared;
    let result = match run_permitted(executable, args, None, cancel, timeout, permit) {
        // A background engine that outgrew its share of the budget runs again alone, under
        // the whole budget.
        Err(Error::Memory { .. }) if shared => {
            let permit = acquire_slot(cancel, true, true)?;
            run_permitted(executable, args, None, cancel, timeout, permit)
        }
        result => result,
    };
    log_outcome(args, &result);

    result
}

// Logs engine runs that went wrong in a way worth knowing later.
//
// That covers runs stopped for memory or time, runs with too much output, and runs killed
// by a signal, which usually means a crash. Ordinary failures, such as bytes that do not
// decode, are left to their callers.
fn log_outcome(args: &[&OsStr], result: &Result<std::process::Output>) {
    let command = args
        .first()
        .map_or_else(String::new, |a| a.to_string_lossy().into_owned());
    match result {
        Err(Error::Memory { limit }) => log::warn!(
            target: "kirin::engine",
            "Kuna {command} stopped at its memory limit ({} MiB)",
            limit >> 20
        ),
        Err(Error::Engine(message)) => {
            log::warn!(target: "kirin::engine", "Kuna {command}: {message}")
        }
        Ok(output) => {
            #[cfg(not(unix))]
            let _ = output;
            #[cfg(unix)]
            if let Some(signal) = std::os::unix::process::ExitStatusExt::signal(&output.status) {
                let errors = String::from_utf8_lossy(&output.stderr);
                log::warn!(
                    target: "kirin::engine",
                    "Kuna {command} was killed by signal {signal}: {}",
                    errors.trim().lines().last().unwrap_or_default()
                );
            }
        }
        Err(_) => {}
    }
}

/// Runs the engine like `run`, with `input` written to its standard input.
///
/// `kuna demangle` reads names there because the names of a program may not fit on a
/// command line.
pub(crate) fn run_with_input(
    executable: &Path,
    args: &[&OsStr],
    input: Vec<u8>,
    cancel: &Cancellation,
    timeout: Duration,
) -> Result<Vec<u8>> {
    let permit = acquire(cancel, false)?;
    let result = run_permitted(executable, args, Some(input), cancel, timeout, permit);
    log_outcome(args, &result);
    checked_output(result?)
}

fn run_permitted(
    executable: &Path,
    args: &[&OsStr],
    input: Option<Vec<u8>>,
    cancel: &Cancellation,
    timeout: Duration,
    permit: Permit,
) -> Result<std::process::Output> {
    let limit = permit.limit;
    let background = permit.background;
    let mut command = engine_command(executable, limit);
    if background {
        yield_to_foreground(&mut command);
    }
    command
        .args(args)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command
        .spawn()
        .map_err(|e| Error::Engine(format!("Cannot start {}: {e}", executable.display())))?;

    // Input is written from a thread, so an engine that answers as it reads cannot fill its
    // output pipe while this thread waits to write. Dropping the pipe ends the input.
    if let (Some(input), Some(mut stdin)) = (input, child.stdin.take()) {
        thread::spawn(move || {
            use std::io::Write;
            let _ = stdin.write_all(&input);
        });
    }
    let overflow = Arc::new(AtomicBool::new(false));
    let out = child.stdout.take().expect("piped stdout");
    let err = child.stderr.take().expect("piped stderr");
    let stdout_flag = overflow.clone();
    let stderr_flag = overflow.clone();
    let output = output_limit(args);
    let stdout = thread::spawn(move || drain(out, output, stdout_flag));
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
                break Err(Error::Memory { limit });
            }
        }
        if cancel.is_cancelled() || overflow.load(Ordering::Relaxed) || started.elapsed() > timeout
        {
            terminate(&mut child);
            let _ = child.wait();
            break Err(if cancel.is_cancelled() {
                Error::Cancelled
            } else if overflow.load(Ordering::Relaxed) {
                Error::Engine(OUTPUT_OVERFLOW.into())
            } else {
                Error::Engine(TIMED_OUT.into())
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
        return Err(Error::Memory { limit });
    }

    if background && peak > 0 {
        record_peak(peak);
    }
    drop(permit);

    if overflow.load(Ordering::Relaxed) {
        return Err(Error::Engine(OUTPUT_OVERFLOW.into()));
    }
    Ok(std::process::Output {
        status,
        stdout: output,
        stderr: errors,
    })
}

pub(crate) fn terminate(child: &mut std::process::Child) {
    #[cfg(unix)]
    {
        // The child owns a new process group; descendants must not keep output pipes alive.
        unsafe {
            libc::kill(-(child.id() as i32), libc::SIGKILL);
        }
    }
    let _ = child.kill();
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::kuna::memory::{MINIMUM_LIMIT, MemoryPolicy, memory_limit, set_memory_policy};
    #[test]
    fn cancellation_reaps_a_running_process_and_its_descendants() {
        let cancel = Cancellation::default();
        let request = cancel.clone();
        let start = Instant::now();
        let worker = thread::spawn(move || {
            run(
                Path::new("/bin/sh"),
                &[OsStr::new("-c"), OsStr::new("sleep 20 & wait")],
                &request,
                Duration::from_secs(30),
            )
        });
        thread::sleep(Duration::from_millis(100));
        cancel.cancel();
        assert!(matches!(worker.join().unwrap(), Err(Error::Cancelled)));
        assert!(start.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn the_memory_cap_applies_to_engines_and_reports_exhaustion() {
        set_memory_policy(MemoryPolicy::Limit(MINIMUM_LIMIT));
        assert_eq!(memory_limit(), Some(MINIMUM_LIMIT));
        let output = run_output(
            Path::new("/bin/sh"),
            &[OsStr::new("-c"), OsStr::new("ulimit -d; ulimit -c")],
            &Cancellation::default(),
            Duration::from_secs(5),
        )
        .unwrap();

        // A data backstop 50% above the cap (none on macOS) and no core file.
        let limits = String::from_utf8_lossy(&output.stdout);
        if cfg!(target_os = "macos") {
            assert!(limits.ends_with("\n0\n"), "{limits}");
        } else {
            assert_eq!(limits, format!("{}\n0\n", MINIMUM_LIMIT / 2048 * 3));
        }

        // The watchdog, not the backstop, stops a process resident above the cap.
        if Path::new("/usr/bin/python3").exists() {
            let started = Instant::now();
            let watched = run_output(
                Path::new("/usr/bin/python3"),
                &[
                    OsStr::new("-c"),
                    OsStr::new("import time; b = bytearray(300 << 20); time.sleep(10)"),
                ],
                &Cancellation::default(),
                Duration::from_secs(20),
            );
            assert!(matches!(watched, Err(Error::Memory { .. })), "{watched:?}");
            assert!(started.elapsed() < Duration::from_secs(5));
        }
        let exhausted = run_output(
            Path::new("/bin/sh"),
            &[
                OsStr::new("-c"),
                OsStr::new("echo 'memory allocation of 8 bytes failed' >&2; exit 134"),
            ],
            &Cancellation::default(),
            Duration::from_secs(5),
        );
        assert!(matches!(exhausted, Err(Error::Memory { limit }) if limit == MINIMUM_LIMIT));

        set_memory_policy(MemoryPolicy::Automatic);
        assert!(memory_limit().is_some_and(|limit| limit >= 512 << 20));
    }
}
