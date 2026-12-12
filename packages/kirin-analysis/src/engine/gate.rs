//! Kirin limits how many engine runs can start at once.
//!
//! At most two foreground engines run at once. Background engines run only while no foreground
//! engine runs or waits. The user setting and the available memory limit the number of background
//! engines.

use super::{
    memory::{background_limit, memory_fit, memory_limit},
    process::Cancellation,
};
use crate::{Error, Result};
use std::{sync::Condvar, thread, time::Duration};

/// Engine runs that hold a slot or wait for one.
#[derive(Default)]
struct Slots {
    foreground: usize,
    background: usize,

    /// Foreground runs waiting for a slot. A background engine does not start while any run waits.
    foreground_waiters: usize,

    /// If true, a background engine runs alone with the whole background budget.
    exclusive: bool,
}

static SLOTS: std::sync::Mutex<Slots> = std::sync::Mutex::new(Slots {
    foreground: 0,
    background: 0,
    foreground_waiters: 0,
    exclusive: false,
});

/// Wakes runs that wait for a slot when a permit frees one.
static FREED: Condvar = Condvar::new();

/// Engine slot that a run holds until the permit is dropped.
///
/// Dropping the permit frees the slot.
pub(crate) struct Permit {
    pub(super) background: bool,
    exclusive: bool,

    /// If true, the automatic cap was divided between background engines.
    pub(super) shared: bool,

    /// Memory cap of the run's engine, or `None` if the engine is uncapped.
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
        FREED.notify_all();
    }
}

/// Waits for a foreground or background engine slot.
pub(crate) fn acquire(cancel: &Cancellation, background: bool) -> Result<Permit> {
    acquire_slot(cancel, background, false)
}

/// Waits for an engine slot.
///
/// An `exclusive` background engine runs alone with the whole background budget.
///
/// # Errors
///
/// Returns `Error::Cancelled` if `cancel` fires while waiting.
pub(super) fn acquire_slot(
    cancel: &Cancellation,
    background: bool,
    exclusive: bool,
) -> Result<Permit> {
    let mut slots = SLOTS.lock().unwrap();
    if !background {
        slots.foreground_waiters += 1;
    }

    loop {
        if cancel.is_cancelled() {
            if !background {
                slots.foreground_waiters -= 1;
            }
            return Err(Error::Cancelled);
        }

        if !background && slots.foreground < 2 {
            slots.foreground += 1;
            slots.foreground_waiters -= 1;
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
            && (if exclusive {
                slots.background == 0
            } else {
                slots.background == 0 || slots.background < background_parallelism()
            })
        {
            slots.background += 1;
            slots.exclusive = exclusive;
            let running = slots.background;
            drop(slots);

            // The engines running beside this one share the background budget.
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

        // Cancellation does not signal `FREED`, so the wait wakes every 50 ms to check for it.
        slots = FREED
            .wait_timeout(slots, Duration::from_millis(50))
            .unwrap()
            .0;
    }
}

/// User setting for how many background engines run at once.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EngineCount {
    /// One engine for every core but one. Fewer run if memory is short.
    #[default]
    Automatic,

    /// At most this many engines. Fewer run if memory is short.
    Fixed(usize),
}

static COUNT: std::sync::RwLock<EngineCount> = std::sync::RwLock::new(EngineCount::Automatic);

/// Sets the background engine count for engines started after this call.
pub fn set_engine_count(count: EngineCount) {
    *COUNT.write().unwrap() = count;
}

/// Returns the largest number of background engines that automatic analysis uses.
///
/// This is every core but one. The remaining core is left for the interface.
pub fn engine_ceiling() -> usize {
    thread::available_parallelism()
        .map_or(1, |cores| cores.get())
        .saturating_sub(1)
        .max(1)
}

/// Returns how many background engines may run at once.
///
/// The count comes from the user setting or from the automatic count. It is lowered to fit the
/// memory that engines need. `memory_fit` estimates that memory.
pub fn background_parallelism() -> usize {
    let wanted = match *COUNT.read().unwrap() {
        EngineCount::Fixed(count) => count.max(1),
        EngineCount::Automatic => engine_ceiling(),
    };
    if wanted == 1 {
        return 1;
    }

    wanted.min(memory_fit())
}
