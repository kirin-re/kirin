//! Bounded, cancellable subprocess execution. Never run this on a rendering thread.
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

#[derive(Clone, Default)]
pub struct Cancellation(Arc<AtomicBool>);
impl Cancellation {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}
const OUTPUT_LIMIT: u64 = 64 * 1024 * 1024;
fn drain(mut stream: impl Read, overflow: Arc<AtomicBool>) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    stream
        .by_ref()
        .take(OUTPUT_LIMIT + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > OUTPUT_LIMIT {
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

/// Per-process engine memory cap, in bytes; `None` is uncapped.
///
/// Engine memory grows with the input far beyond its size, so an uncapped engine
/// can push the system out of memory and get unrelated applications killed.
/// Enforcement is portable: the runner samples the engine's resident memory and
/// stops it past the cap. On Unix a data limit 50% above the cap also stops
/// allocation bursts faster than sampling. Two engines may run at once, so the
/// automatic cap is 40% of the memory available when each starts.
/// `KIRIN_KUNA_MEMORY_MIB` overrides the preference; `0` removes the cap.
pub(crate) fn memory_limit() -> Option<u64> {
    if let Some(mebibytes) = std::env::var("KIRIN_KUNA_MEMORY_MIB")
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
    {
        return (mebibytes > 0).then(|| mebibytes.saturating_mul(1 << 20));
    }
    match *POLICY.read().unwrap() {
        MemoryPolicy::Automatic => automatic_limit(),
        MemoryPolicy::Limit(bytes) => Some(bytes.max(MINIMUM_LIMIT)),
        MemoryPolicy::Unlimited => None,
    }
}
/// The smallest cap honoured; below this even small inputs fail.
pub const MINIMUM_LIMIT: u64 = 256 << 20;
/// How much memory each engine process may use.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MemoryPolicy {
    /// 40% of the memory available when the engine starts, at least 512 MiB.
    #[default]
    Automatic,
    /// A fixed cap in bytes.
    Limit(u64),
    Unlimited,
}
static POLICY: std::sync::RwLock<MemoryPolicy> = std::sync::RwLock::new(MemoryPolicy::Automatic);
/// Applies to engines started from now on.
pub fn set_memory_policy(policy: MemoryPolicy) {
    *POLICY.write().unwrap() = policy;
}
/// The cap `Automatic` would choose now, for display.
pub fn automatic_limit() -> Option<u64> {
    Some((available_memory()? / 5 * 2).max(512 << 20))
}
fn available_memory() -> Option<u64> {
    let mut system = sysinfo::System::new();
    system.refresh_memory();
    Some(system.available_memory()).filter(|&bytes| bytes > 0)
}
/// Samples one process's resident memory on any supported platform.
pub(crate) struct MemoryWatch {
    system: sysinfo::System,
    pid: sysinfo::Pid,
    sampled: Instant,
}
impl MemoryWatch {
    const INTERVAL: Duration = Duration::from_millis(50);
    pub(crate) fn new(pid: u32) -> Self {
        Self {
            system: sysinfo::System::new(),
            pid: sysinfo::Pid::from_u32(pid),
            sampled: Instant::now(),
        }
    }
    /// Resident bytes, at most once per interval.
    pub(crate) fn resident(&mut self) -> Option<u64> {
        if self.sampled.elapsed() < Self::INTERVAL {
            return None;
        }
        self.sampled = Instant::now();
        self.system.refresh_processes_specifics(
            sysinfo::ProcessesToUpdate::Some(&[self.pid]),
            sysinfo::ProcessRefreshKind::new().with_memory(),
        );
        self.system.process(self.pid).map(sysinfo::Process::memory)
    }
}
/// Rust's allocation-failure message, printed before the engine aborts.
pub(crate) fn exhausted_memory(stderr: &[u8]) -> bool {
    String::from_utf8_lossy(stderr).contains("memory allocation of")
}

#[derive(Default)]
struct Slots {
    running: usize,
    foreground_waiters: usize,
}
static SLOTS: std::sync::Mutex<Slots> = std::sync::Mutex::new(Slots {
    running: 0,
    foreground_waiters: 0,
});
/// One of the engine slots: two engines run at once at most, and background
/// work only when nothing else runs or waits.
pub(crate) struct Permit;
impl Drop for Permit {
    fn drop(&mut self) {
        SLOTS.lock().unwrap().running -= 1;
    }
}
/// Waits for an engine slot.
pub(crate) fn acquire(cancel: &Cancellation, background: bool) -> Result<Permit> {
    if !background {
        SLOTS.lock().unwrap().foreground_waiters += 1;
    }
    let permit = loop {
        let mut slots = SLOTS.lock().unwrap();
        if cancel.is_cancelled() {
            if !background {
                slots.foreground_waiters -= 1;
            }
            return Err(Error::Cancelled);
        }
        if slots.running < 2
            && (!background || (slots.running == 0 && slots.foreground_waiters == 0))
        {
            slots.running += 1;
            if !background {
                slots.foreground_waiters -= 1;
            }
            break Permit;
        }
        drop(slots);
        thread::sleep(Duration::from_millis(10));
    };
    Ok(permit)
}

/// An engine command in its own process group, with the memory backstop and
/// no core file. `limit` is the memory cap it runs under.
pub(crate) fn engine_command(executable: &Path, limit: Option<u64>) -> Command {
    let mut command = Command::new(executable);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
        unsafe {
            // Only async-signal-safe calls between fork and exec.
            command.pre_exec(move || {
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
    #[cfg(not(unix))]
    let _ = limit;
    command
}

pub(crate) fn run_output_with_priority(
    executable: &Path,
    args: &[&OsStr],
    cancel: &Cancellation,
    timeout: Duration,
    background: bool,
) -> Result<std::process::Output> {
    let _permit = acquire(cancel, background)?;
    let limit = memory_limit();
    let mut command = engine_command(executable, limit);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command
        .spawn()
        .map_err(|e| Error::Engine(format!("Cannot start {}: {e}", executable.display())))?;
    let overflow = Arc::new(AtomicBool::new(false));
    let out = child.stdout.take().expect("piped stdout");
    let err = child.stderr.take().expect("piped stderr");
    let stdout_flag = overflow.clone();
    let stderr_flag = overflow.clone();
    let stdout = thread::spawn(move || drain(out, stdout_flag));
    let stderr = thread::spawn(move || drain(err, stderr_flag));
    let started = Instant::now();
    let mut watch = limit.map(|_| MemoryWatch::new(child.id()));
    let status = loop {
        if let (Some(limit), Some(watch)) = (limit, watch.as_mut())
            && watch.resident().is_some_and(|resident| resident > limit)
        {
            terminate(&mut child);
            let _ = child.wait();
            break Err(Error::Memory { limit });
        }
        if cancel.is_cancelled() || overflow.load(Ordering::Relaxed) || started.elapsed() > timeout
        {
            terminate(&mut child);
            let _ = child.wait();
            break Err(if cancel.is_cancelled() {
                Error::Cancelled
            } else if overflow.load(Ordering::Relaxed) {
                Error::Engine("Kuna output exceeded the query limit".into())
            } else {
                Error::Engine("Kuna query timed out".into())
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
        return Err(Error::Memory { limit });
    }
    if overflow.load(Ordering::Relaxed) {
        return Err(Error::Engine("Kuna output exceeded the query limit".into()));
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
        // SAFETY: only this test reads or writes this variable.
        unsafe { std::env::set_var("KIRIN_KUNA_MEMORY_MIB", "64") };
        assert_eq!(memory_limit(), Some(64 << 20));
        let output = run_output(
            Path::new("/bin/sh"),
            &[OsStr::new("-c"), OsStr::new("ulimit -d; ulimit -c")],
            &Cancellation::default(),
            Duration::from_secs(5),
        )
        .unwrap();
        assert_eq!(String::from_utf8_lossy(&output.stdout), "98304\n0\n");
        // The watchdog, not the backstop, stops a process resident above the cap.
        if Path::new("/usr/bin/python3").exists() {
            let started = Instant::now();
            let watched = run_output(
                Path::new("/usr/bin/python3"),
                &[
                    OsStr::new("-c"),
                    OsStr::new("import time; b = bytearray(80 << 20); time.sleep(10)"),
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
        assert!(matches!(exhausted, Err(Error::Memory { limit }) if limit == 64 << 20));
        unsafe { std::env::remove_var("KIRIN_KUNA_MEMORY_MIB") };
        assert!(memory_limit().is_some_and(|limit| limit >= 512 << 20));
    }
}
