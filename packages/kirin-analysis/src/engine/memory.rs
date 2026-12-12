//! Kirin limits how much memory each engine process may use.
//!
//! The user's memory policy sets the cap of each run. Kirin also samples the resident memory of a
//! process for the watchdog and estimates how many background engines fit at once.

use std::time::{Duration, Instant};

/// Returns the memory cap in bytes for one engine process, or `None` if uncapped.
///
/// An engine can use far more memory than the size of its input. An uncapped engine can push the
/// system out of memory and get unrelated applications killed.
///
/// - The runner samples the resident memory of the engine and stops it past the cap. This works on
///   every platform.
/// - On Unix, a data limit 50% above the cap also stops allocation bursts that sampling would catch
///   too late.
/// - Two foreground engines may run at once. The automatic cap is therefore 40% of the memory
///   available when each engine starts.
/// - Background engines running together divide one such cap (`background_parallelism`).
pub(crate) fn memory_limit() -> Option<u64> {
    match *POLICY.read().unwrap() {
        MemoryPolicy::Automatic => automatic_limit(),
        MemoryPolicy::Limit(bytes) => Some(bytes.max(MINIMUM_LIMIT)),
        MemoryPolicy::Unlimited => None,
    }
}

/// Smallest memory cap in bytes that Kirin applies. A smaller `MemoryPolicy::Limit` is raised
/// to this value.
pub const MINIMUM_LIMIT: u64 = 256 << 20;

/// User policy for how much memory each engine process may use.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MemoryPolicy {
    /// The cap is 40% of the memory available when the engine starts. It is never below 512 MiB.
    #[default]
    Automatic,

    /// The cap is this many bytes. A smaller value is raised to `MINIMUM_LIMIT`.
    Limit(u64),

    /// Engines run without a memory cap.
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
    let mut system = sysinfo::System::new().ok()?;
    system.refresh_memory();
    Some(system.available_memory()).filter(|&bytes| bytes > 0)
}

// Returns the cap set by the user, or `None` under the automatic policy.
fn fixed_limit() -> Option<u64> {
    if *POLICY.read().unwrap() == MemoryPolicy::Automatic {
        None
    } else {
        memory_limit()
    }
}

// Returns the cap for a background engine when `share` engines run together. The second value is
// true if the cap was divided.
//
// The automatic cap is divided between the engines. A cap set by the user applies to each engine
// unchanged.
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

/// Memory figures in bytes for this process and for the whole system.
///
/// Each field is `None` where the platform does not report it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Memory {
    /// Resident memory of the current process.
    pub resident: Option<u64>,

    /// Memory that the system reports as available.
    pub available: Option<u64>,

    /// Total memory of the system.
    pub total: Option<u64>,
}

/// Returns the current [`Memory`] figures.
pub fn memory_now() -> Memory {
    let mut system = sysinfo::System::new().ok();
    if let Some(system) = &mut system {
        system.refresh_memory();
    }
    let reported =
        |read: fn(&sysinfo::System) -> u64| system.as_ref().map(read).filter(|&bytes| bytes > 0);
    Memory {
        resident: MemoryWatch::new(std::process::id()).sample(),
        available: reported(sysinfo::System::available_memory),
        total: reported(sysinfo::System::total_memory),
    }
}

/// Watchdog sampler for the resident memory of a single process.
pub(crate) struct MemoryWatch {
    /// Process reader. It is `None` if `sysinfo` cannot read processes on this platform.
    system: Option<sysinfo::System>,
    pid: sysinfo::Pid,
    sampled: Instant,
}

impl MemoryWatch {
    const INTERVAL: Duration = Duration::from_millis(50);

    /// Returns a watch of the process with id `pid`.
    pub(crate) fn new(pid: u32) -> Self {
        Self {
            system: sysinfo::System::new().ok(),
            pid: sysinfo::Pid::from_u32(pid),
            sampled: Instant::now(),
        }
    }

    /// Returns the resident memory in bytes.
    ///
    /// Returns `None` if the last sample was taken less than an interval ago.
    pub(crate) fn resident(&mut self) -> Option<u64> {
        if self.sampled.elapsed() < Self::INTERVAL {
            return None;
        }
        self.sampled = Instant::now();
        self.sample()
    }

    /// Returns the resident memory in bytes now.
    pub(crate) fn sample(&mut self) -> Option<u64> {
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
        let system = self.system.as_mut()?;
        system.refresh_processes_specifics(
            sysinfo::ProcessesToUpdate::Some(&[self.pid]),
            true,
            sysinfo::ProcessRefreshKind::nothing().with_memory(),
        );
        system.process(self.pid).map(sysinfo::Process::memory)
    }
}

/// Returns `true` if `stderr` contains the message that Rust prints when an allocation fails and
/// aborts the process.
pub(crate) fn exhausted_memory(stderr: &[u8]) -> bool {
    String::from_utf8_lossy(stderr).contains("memory allocation of")
}

// Peaks of the most recent background engines. The newest peak is last.
static PEAKS: std::sync::Mutex<std::collections::VecDeque<u64>> =
    std::sync::Mutex::new(std::collections::VecDeque::new());

/// Records `bytes` as the peak memory of a background engine.
///
/// `memory_fit` reads the recorded peaks.
pub(crate) fn record_peak(bytes: u64) {
    let mut peaks = PEAKS.lock().unwrap();
    if peaks.len() >= 16 {
        peaks.pop_front();
    }
    peaks.push_back(bytes);
}

// Returns how many background engines fit in memory.
//
// - Under the automatic policy, each engine is counted at twice the largest recent background peak,
//   against 40% of the available memory.
// - With a cap set by the user, each engine is counted at that cap, against 80% of the available
//   memory.
// - Until a background engine has been measured, the count is one.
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
