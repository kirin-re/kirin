//! Memory allowance of background decoding.
//!
//! Background decoding pauses before the machine runs short of memory. The user sets the limit as
//! an [`Allowance`].

use super::BackgroundAnalysis;

/// Memory limit for Kirin's own analysis.
///
/// Background decoding pauses when Kirin uses more memory than the limit. Staying under the limit
/// keeps a large binary from running the machine out of memory.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Allowance {
    /// Allows Kirin up to 60% of the machine memory.
    ///
    /// At least a tenth of the machine memory, and at least 1 GiB, stays available for the engines
    /// and other programs.
    #[default]
    Automatic,

    /// Allows Kirin up to this many bytes. The reserve is the same as for `Automatic`.
    Limit(u64),

    /// Never pauses for memory.
    Unlimited,
}

static ALLOWANCE: std::sync::RwLock<Allowance> = std::sync::RwLock::new(Allowance::Automatic);

/// Sets the memory allowance for background decoding.
///
/// The new allowance applies from the next batch.
pub fn set_allowance(allowance: Allowance) {
    *ALLOWANCE.write().unwrap() = allowance;
}

fn allowance() -> Allowance {
    *ALLOWANCE.read().unwrap()
}

/// Returns the number of bytes that `Allowance::Automatic` allows on this machine. The value is for
/// display.
///
/// # Returns
///
/// Returns `None` if the platform does not report total memory.
pub fn automatic_allowance() -> Option<u64> {
    kirin_analysis::memory_now()
        .total
        .map(|total| total / 10 * 6)
}

impl Allowance {
    /// Returns `true` if analysis that uses `memory` exceeds this allowance.
    ///
    /// If `resumed` is set, the user resumed analysis past the allowance at that memory use.
    /// Analysis may then continue for one more step beyond it. A step is a twentieth of the machine
    /// memory and at least 1 GiB.
    fn exceeded(
        self,
        memory: kirin_analysis::Memory,
        resumed: Option<kirin_analysis::Memory>,
    ) -> bool {
        const GIB: u64 = 1 << 30;
        let total = memory.total.unwrap_or(0);
        let step = (total / 20).max(GIB);
        let (cap, reserve) = match self {
            Allowance::Unlimited => return false,
            Allowance::Automatic => (total / 10 * 6, (total / 10).max(GIB)),
            Allowance::Limit(bytes) => (bytes, (total / 10).max(GIB)),
        };
        let (cap, reserve) = match resumed {
            Some(resumed) => (
                cap.max(resumed.resident.unwrap_or(0)).saturating_add(step),
                reserve
                    .min(resumed.available.unwrap_or(u64::MAX))
                    .saturating_sub(step)
                    .max(GIB / 2),
            ),
            None => (cap, reserve),
        };

        // A platform that reports no memory figures never pauses analysis.
        memory
            .resident
            .is_some_and(|resident| cap > 0 && resident > cap)
            || memory
                .available
                .is_some_and(|available| available < reserve)
    }
}

impl BackgroundAnalysis {
    /// Pauses analysis and adds a note when Kirin uses more memory than the allowance permits.
    pub(super) fn pause_over_allowance(&self, notes: &mut Vec<String>) {
        let memory = kirin_analysis::memory_now();
        let mut q = self.queue.lock().unwrap();
        if !q.pending.is_empty() && !q.paused && allowance().exceeded(memory, q.resumed) {
            q.paused = true;
            q.budget_pause = true;
            let gib = |bytes: Option<u64>| {
                bytes.map_or("?".into(), |bytes| {
                    format!("{:.1}", bytes as f64 / (1u64 << 30) as f64)
                })
            };
            notes.push(format!(
                "Automatic analysis paused to keep memory free: Kirin holds {} GiB and \
                     {} GiB of memory is available. Resume from the status bar to go on, \
                     or change Analysis memory in Preferences → Analysis.",
                gib(memory.resident),
                gib(memory.available)
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_allowance_pauses_before_the_machine_runs_short() {
        const GIB: u64 = 1 << 30;
        let at = |resident: u64, available: u64| kirin_analysis::Memory {
            resident: Some(resident * GIB),
            available: Some(available * GIB),
            total: Some(32 * GIB),
        };

        // Automatic allows Kirin up to 60% (19.2 GiB) and keeps 3.2 GiB available.
        assert!(!Allowance::Automatic.exceeded(at(8, 16), None));
        assert!(Allowance::Automatic.exceeded(at(20, 10), None));
        assert!(Allowance::Automatic.exceeded(at(4, 3), None));
        assert!(Allowance::Limit(4 * GIB).exceeded(at(5, 16), None));
        assert!(!Allowance::Unlimited.exceeded(at(31, 0), None));

        // After resuming, analysis may use one more step (1.6 GiB here) beyond its memory use at
        // that point.
        let resumed = Some(at(20, 10));
        assert!(!Allowance::Automatic.exceeded(at(21, 9), resumed));
        assert!(Allowance::Automatic.exceeded(at(22, 8), resumed));
        let resumed = Some(at(4, 3));
        assert!(!Allowance::Automatic.exceeded(at(5, 2), resumed));
        assert!(Allowance::Automatic.exceeded(at(5, 1), resumed));

        // With no memory reported, nothing is paused.
        assert!(!Allowance::Automatic.exceeded(kirin_analysis::Memory::default(), None));
    }
}
