//! Bounded, cancellable subprocess runner for Kuna (run on worker threads).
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
/// A string inventory grows with its input and cannot be read in parts as
/// a decoding window is (`decode::split_listing`): a 30 MB Rust program's
/// prints 107 MB.
const STRINGS_OUTPUT_LIMIT: u64 = 1024 * 1024 * 1024;
/// The error of a run stopped for taking longer than its limit.
pub(crate) const TIMED_OUT: &str = "Kuna query timed out";
/// The error of a run whose output passed its limit.
pub(crate) const OUTPUT_OVERFLOW: &str = "Kuna output exceeded the query limit";
/// How much a run of the engine with `args` may print.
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

/// Per-process engine memory cap, in bytes; `None` is uncapped.
///
/// Engine memory grows with the input far beyond its size, so an uncapped engine
/// can push the system out of memory and get unrelated applications killed.
/// Enforcement is portable: the runner samples the engine's resident memory and
/// stops it past the cap. On Unix a data limit 50% above the cap also stops
/// allocation bursts faster than sampling. Two foreground engines may run at
/// once, so the automatic cap is 40% of the memory available when each
/// starts; background engines running together divide one such cap
/// (`background_parallelism`).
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
/// This process's resident memory and the system's available and total
/// memory, in bytes, where the platform reports them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Memory {
    pub resident: Option<u64>,
    pub available: Option<u64>,
    pub total: Option<u64>,
}
/// Reads [`Memory`] now.
pub fn memory_now() -> Memory {
    let mut system = sysinfo::System::new();
    system.refresh_memory();
    let mut watch = MemoryWatch::new(std::process::id());
    watch.sampled = Instant::now() - MemoryWatch::INTERVAL;
    Memory {
        resident: watch.resident(),
        available: Some(system.available_memory()).filter(|&bytes| bytes > 0),
        total: Some(system.total_memory()).filter(|&bytes| bytes > 0),
    }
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
        // Linux: the process's own status file. `sysinfo` lists every
        // process in /proc to refresh one, a cost each sample would pay.
        #[cfg(target_os = "linux")]
        if let Some(resident) = std::fs::read_to_string(format!("/proc/{}/status", self.pid))
            .ok()
            .and_then(|status| {
                status
                    .lines()
                    .find_map(|line| line.strip_prefix("VmRSS:"))
                    .and_then(|value| {
                        value
                            .trim()
                            .trim_end_matches("kB")
                            .trim()
                            .parse::<u64>()
                            .ok()
                    })
            })
        {
            return Some(resident * 1024);
        }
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
    foreground: usize,
    background: usize,
    foreground_waiters: usize,
    /// Background runs a job is waiting for, or will soon: they start
    /// before windows fetched ahead for later jobs (`fetch_ahead`).
    urgent_waiters: usize,
    /// A background engine runs alone, with the whole background budget.
    exclusive: bool,
}
static SLOTS: std::sync::Mutex<Slots> = std::sync::Mutex::new(Slots {
    foreground: 0,
    background: 0,
    foreground_waiters: 0,
    urgent_waiters: 0,
    exclusive: false,
});

thread_local! {
    /// This thread fetches windows ahead for later jobs.
    static AHEAD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Marks the calling thread as fetching windows ahead for later jobs: its
/// engines start only when no other background run waits.
pub(crate) fn fetch_ahead_here() {
    AHEAD.set(true);
}
/// One of the engine slots, and the memory cap its engine runs under. Two
/// foreground engines run at once at most. Background engines run only while
/// no foreground engine runs or waits, as many at once as
/// `background_parallelism` allows.
pub(crate) struct Permit {
    background: bool,
    exclusive: bool,
    /// The automatic cap was divided between background engines.
    shared: bool,
    pub(crate) limit: Option<u64>,
}
impl Drop for Permit {
    fn drop(&mut self) {
        let mut slots = SLOTS.lock().unwrap();
        if self.background {
            slots.background -= 1;
            if self.exclusive {
                slots.exclusive = false;
            }
        } else {
            slots.foreground -= 1;
        }
    }
}
/// Waits for an engine slot.
pub(crate) fn acquire(cancel: &Cancellation, background: bool) -> Result<Permit> {
    acquire_slot(cancel, background, false)
}
/// Waits for a slot; an exclusive background engine runs alone.
fn acquire_slot(cancel: &Cancellation, background: bool, exclusive: bool) -> Result<Permit> {
    let urgent = background && !AHEAD.get();
    if !background {
        SLOTS.lock().unwrap().foreground_waiters += 1;
    }
    if urgent {
        SLOTS.lock().unwrap().urgent_waiters += 1;
    }
    loop {
        let mut slots = SLOTS.lock().unwrap();
        if cancel.is_cancelled() {
            if !background {
                slots.foreground_waiters -= 1;
            }
            if urgent {
                slots.urgent_waiters -= 1;
            }
            return Err(Error::Cancelled);
        }
        if !background && slots.foreground < 2 {
            slots.foreground += 1;
            slots.foreground_waiters -= 1;
            drop(slots);
            return Ok(Permit {
                background,
                exclusive,
                shared: false,
                limit: memory_limit(),
            });
        }
        if background
            && slots.foreground == 0
            && slots.foreground_waiters == 0
            && !slots.exclusive
            && (urgent || slots.urgent_waiters == 0)
            && (if exclusive {
                slots.background == 0
            } else {
                slots.background == 0 || slots.background < background_parallelism()
            })
        {
            slots.background += 1;
            slots.exclusive = exclusive;
            if urgent {
                slots.urgent_waiters -= 1;
            }
            let running = slots.background;
            drop(slots);
            // The engines running beside it share the background budget.
            let share = if exclusive {
                1
            } else {
                running.max(background_parallelism())
            };
            let (limit, shared) = background_limit(share);
            return Ok(Permit {
                background,
                exclusive,
                shared,
                limit,
            });
        }
        drop(slots);
        thread::sleep(Duration::from_millis(10));
    }
}

/// The most memory recent background engines used, newest last.
static PEAKS: std::sync::Mutex<std::collections::VecDeque<u64>> =
    std::sync::Mutex::new(std::collections::VecDeque::new());

pub(crate) fn record_peak(bytes: u64) {
    let mut peaks = PEAKS.lock().unwrap();
    if peaks.len() >= 16 {
        peaks.pop_front();
    }
    peaks.push_back(bytes);
}

/// How many background engines run at once.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EngineCount {
    /// Adjusted while decoding runs (`adjust_background`).
    #[default]
    Automatic,
    /// At most this many, as memory allows.
    Fixed(usize),
}
static COUNT: std::sync::RwLock<EngineCount> = std::sync::RwLock::new(EngineCount::Automatic);
/// The automatic count now; `adjust_background` moves it. Zero until it
/// first does: then half the ceiling, as memory allows.
static TARGET: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn target() -> usize {
    match TARGET.load(std::sync::atomic::Ordering::Relaxed) {
        0 => (engine_ceiling() / 2).max(2),
        target => target,
    }
    .clamp(1, engine_ceiling())
}

/// Applies to engines started from now on.
pub fn set_engine_count(count: EngineCount) {
    *COUNT.write().unwrap() = count;
}

/// The most background engines automatic analysis uses: every core but one,
/// which the interface keeps.
pub fn engine_ceiling() -> usize {
    thread::available_parallelism()
        .map_or(1, |cores| cores.get())
        .saturating_sub(1)
        .max(1)
}

/// How many background engines fit in memory: that many at twice the
/// largest recent background peak in the background budget (40% of
/// available memory, one engine's automatic cap); with a user-set cap, that
/// many at the cap in 80% of it. One until a background engine was
/// measured.
fn memory_fit() -> usize {
    let Some(peak) = PEAKS.lock().unwrap().iter().copied().max() else {
        return 1;
    };
    let Some(available) = available_memory() else {
        return 1;
    };
    let fit = match fixed_limit() {
        Some(limit) => available / 5 * 4 / limit.max(1),
        None => available / 5 * 2 / peak.saturating_mul(2).max(1),
    };
    usize::try_from(fit).unwrap_or(usize::MAX).max(1)
}

/// How many background engines may run at once: the user's count or the
/// automatic one, as many as fit in memory.
pub fn background_parallelism() -> usize {
    let wanted = match *COUNT.read().unwrap() {
        EngineCount::Fixed(count) => count.max(1),
        EngineCount::Automatic => target(),
    };
    if wanted == 1 {
        return 1;
    }
    wanted.min(memory_fit())
}

/// Moves the automatic count by what the last stretch of decoding showed:
/// one fewer when fetched windows waited for analysis to read them (more
/// engines would only wait too), else one more when analysis waited for
/// engines.
pub fn adjust_background(analysis_waited: bool, windows_waited: bool) {
    use std::sync::atomic::Ordering;
    let current = target();
    let next = if windows_waited {
        current.saturating_sub(1).max(1)
    } else if analysis_waited {
        (current + 1)
            .min(engine_ceiling())
            .min(memory_fit().max(current))
    } else {
        current
    };
    TARGET.store(next, Ordering::Relaxed);
}

/// The cap the user set, if any, rather than the automatic one.
fn fixed_limit() -> Option<u64> {
    let automatic = std::env::var("KIRIN_KUNA_MEMORY_MIB").is_err()
        && *POLICY.read().unwrap() == MemoryPolicy::Automatic;
    if automatic { None } else { memory_limit() }
}

/// A background engine's cap while `share` engines split the budget, and
/// whether it was divided: the automatic cap divided between them, or the
/// user's cap.
fn background_limit(share: usize) -> (Option<u64>, bool) {
    if share > 1 && fixed_limit().is_none() && memory_limit().is_some() {
        (
            automatic_limit().map(|limit| (limit / share as u64).max(MINIMUM_LIMIT)),
            true,
        )
    } else {
        (memory_limit(), false)
    }
}

/// An engine command in its own process group, with the memory backstop and
/// no core file. `limit` is the memory cap it runs under.
///
/// The backstop is a data rlimit, except on macOS: its allocator maps memory
/// that `RLIMIT_DATA` does not count, and setting one there made every capped
/// start fail with EINVAL. The resident-memory watchdog is the cap everywhere.
pub(crate) fn engine_command(executable: &Path, limit: Option<u64>) -> Command {
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut command = Command::new(executable);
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

/// Background engines run at a lower scheduling priority, so the interface
/// and foreground engines keep their cores while several decode at once.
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

/// Lowers the calling thread's scheduling priority, as background engines
/// run (Linux schedules threads individually).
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
    if crate::server::decodes()
        && args
            .first()
            .is_some_and(|command| *command == "raw-pcode" || *command == "disassemble")
        && let Some(result) = crate::server::decode(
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
        // A background engine that outgrew its share of the budget runs
        // again alone, under the whole of it.
        Err(Error::Memory { .. }) if shared => {
            let permit = acquire_slot(cancel, true, true)?;
            run_permitted(executable, args, None, cancel, timeout, permit)
        }
        result => result,
    };
    log_outcome(args, &result);
    result
}

/// Logs engine runs that went wrong in a way worth knowing later: stopped
/// for memory or time, too much output, or killed by a signal (a crash).
/// Ordinary failures (bytes that do not decode) are left to their callers.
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

/// `run`, with `input` on the engine's standard input (`kuna demangle`
/// reads names there: a program's may not fit on a command line).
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
    // Written from a thread, so an engine that answers as it reads cannot
    // fill its output pipe while this one waits to write. Dropping the pipe
    // ends the input.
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
    // Background engines are measured even uncapped: how many run at once
    // depends on how much they use.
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
        // A 96 MiB data backstop (none on macOS) and no core file.
        let limits = String::from_utf8_lossy(&output.stdout);
        if cfg!(target_os = "macos") {
            assert!(limits.ends_with("\n0\n"), "{limits}");
        } else {
            assert_eq!(limits, "98304\n0\n");
        }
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
