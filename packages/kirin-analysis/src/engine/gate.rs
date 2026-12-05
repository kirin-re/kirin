//! Which engine runs may start. Two foreground engines run at once at most;
//! background engines run only while no foreground engine runs or waits, as
//! many at once as the user's count and memory allow.
use super::{
    memory::{background_limit, memory_fit, memory_limit},
    process::Cancellation,
};
use crate::{Error, Result};
use std::{thread, time::Duration};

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
    pub(super) background: bool,
    exclusive: bool,
    /// The automatic cap was divided between background engines.
    pub(super) shared: bool,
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
pub(super) fn acquire_slot(
    cancel: &Cancellation,
    background: bool,
    exclusive: bool,
) -> Result<Permit> {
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
