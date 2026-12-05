//! How much memory an engine may use: the user's policy, the cap each run
//! gets from it, the watchdog that samples a process's resident memory, and
//! how many background engines fit at once.
use std::time::{Duration, Instant};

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

/// The cap the user set, if any, rather than the automatic one.
fn fixed_limit() -> Option<u64> {
    let automatic = std::env::var("KIRIN_KUNA_MEMORY_MIB").is_err()
        && *POLICY.read().unwrap() == MemoryPolicy::Automatic;
    if automatic { None } else { memory_limit() }
}

/// A background engine's cap while `share` engines split the budget, and
/// whether it was divided: the automatic cap divided between them, or the
/// user's cap.
pub(super) fn background_limit(share: usize) -> (Option<u64>, bool) {
    if share > 1 && fixed_limit().is_none() && memory_limit().is_some() {
        (
            automatic_limit().map(|limit| (limit / share as u64).max(MINIMUM_LIMIT)),
            true,
        )
    } else {
        (memory_limit(), false)
    }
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

/// How many background engines fit in memory: that many at twice the
/// largest recent background peak in the background budget (40% of
/// available memory, one engine's automatic cap); with a user-set cap, that
/// many at the cap in 80% of it. One until a background engine was
/// measured.
pub(super) fn memory_fit() -> usize {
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
