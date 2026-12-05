//! Decides how much memory an engine may use.
//!
//! The module holds the user memory policy, the cap each run derives from it, the watchdog
//! that samples the resident memory of a process, and the estimate of how many background
//! engines fit at once.

use std::time::{Duration, Instant};

/// Returns the memory cap in bytes for one engine process, or `None` if uncapped.
///
/// Engine memory grows far beyond the size of the input, so an uncapped engine can push
/// the system out of memory and get unrelated applications killed.
///
/// - The runner samples the resident memory of the engine and stops it past the cap. This
///   works on every platform.
/// - On Unix, a data limit 50% above the cap also stops allocation bursts that sampling
///   would catch too late.
/// - Two foreground engines may run at once, so the automatic cap is 40% of the memory
///   available when each engine starts.
/// - Background engines running together divide one such cap (`background_parallelism`).
///
/// `KIRIN_KUNA_MEMORY_MIB` overrides the preference, and `0` removes the cap.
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

/// Smallest memory cap in bytes that is honoured, since even small inputs fail below it.
pub const MINIMUM_LIMIT: u64 = 256 << 20;

/// User policy for how much memory each engine process may use.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MemoryPolicy {
    /// 40% of the memory available when the engine starts, at least 512 MiB.
    #[default]
    Automatic,

    /// Fixed cap in bytes, raised to at least `MINIMUM_LIMIT`.
    Limit(u64),
    Unlimited,
}

static POLICY: std::sync::RwLock<MemoryPolicy> = std::sync::RwLock::new(MemoryPolicy::Automatic);

/// Sets the memory policy for engines started after this call.
pub fn set_memory_policy(policy: MemoryPolicy) {
    *POLICY.write().unwrap() = policy;
}

/// Returns the cap that `MemoryPolicy::Automatic` would choose at this moment.
///
/// Returns `None` if the platform does not report available memory.
pub fn automatic_limit() -> Option<u64> {
    Some((available_memory()? / 5 * 2).max(512 << 20))
}

fn available_memory() -> Option<u64> {
    let mut system = sysinfo::System::new();
    system.refresh_memory();
    Some(system.available_memory()).filter(|&bytes| bytes > 0)
}

// Returns the cap set by the user or the environment, or `None` under the automatic policy.
fn fixed_limit() -> Option<u64> {
    let automatic = std::env::var("KIRIN_KUNA_MEMORY_MIB").is_err()
        && *POLICY.read().unwrap() == MemoryPolicy::Automatic;
    if automatic { None } else { memory_limit() }
}

// Returns the cap for a background engine while `share` engines split the budget, and
// whether the cap was divided. The automatic cap is divided between them, while a cap set
// by the user applies to each engine unchanged.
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

/// Memory figures in bytes for this process and the system.
///
/// Each field is `None` where the platform does not report it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Memory {
    /// Resident memory of the current process.
    pub resident: Option<u64>,
    pub available: Option<u64>,
    pub total: Option<u64>,
}

/// Returns the current [`Memory`] figures.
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

/// Watchdog sampler for the resident memory of a single process.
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

    /// Returns the resident memory in bytes, or `None` if sampled less than an interval ago.
    pub(crate) fn resident(&mut self) -> Option<u64> {
        if self.sampled.elapsed() < Self::INTERVAL {
            return None;
        }
        self.sampled = Instant::now();

        // On Linux, read the status file of the process directly. `sysinfo` lists every
        // process in /proc to refresh a single process, and each sample would pay that cost.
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

/// Returns `true` if `stderr` holds the Rust allocation-failure message printed on abort.
pub(crate) fn exhausted_memory(stderr: &[u8]) -> bool {
    String::from_utf8_lossy(stderr).contains("memory allocation of")
}

// Peak memory of the most recent background engines, newest last.
static PEAKS: std::sync::Mutex<std::collections::VecDeque<u64>> =
    std::sync::Mutex::new(std::collections::VecDeque::new());

pub(crate) fn record_peak(bytes: u64) {
    let mut peaks = PEAKS.lock().unwrap();
    if peaks.len() >= 16 {
        peaks.pop_front();
    }
    peaks.push_back(bytes);
}

// Returns how many background engines fit in memory.
//
// - Under the automatic policy, engines are counted at twice the largest recent background
//   peak against 40% of available memory, which is the automatic cap of one engine.
// - With a cap set by the user, engines are counted at that cap against 80% of available
//   memory.
// - Until a background engine has been measured, the answer is one.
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
