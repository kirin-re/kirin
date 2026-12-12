//! Working copy cleanup.
//!
//! Kirin deletes working copies off the UI thread and tracks whether it is quitting.

use std::sync::Arc;

use crate::state::App;
use kirin_app::knowledge::Knowledge;
use zgui::prelude::*;

/// State of the working-copy discards that are still running and of a quit in progress.
#[derive(Copy, Clone)]
pub struct Cleanup {
    /// Number of discards that have not finished.
    pending: RwSignal<usize, LocalStorage>,
    /// If true, a quit has begun. Knowledge edits are refused from then on, and a second quit does
    /// nothing.
    pub quitting: RwSignal<bool, LocalStorage>,
}

impl Cleanup {
    pub(crate) fn new() -> Self {
        Self {
            pending: RwSignal::new_local(0),
            quitting: RwSignal::new_local(false),
        }
    }
}

/// Deletes the working copy of `document` on a worker.
pub fn discard(document: Arc<Knowledge>) {
    let cleanup = App::get().cleanup;
    cleanup.pending.update(|n| *n += 1);
    crate::state::tasks::run(async move {
        zgui::reactive::blocking(move || kirin_app::project::discard(&document)).await;
        cleanup.pending.update(|n| *n = n.saturating_sub(1));
    });
}

/// Returns `true` once Kirin has started quitting.
pub fn quitting() -> bool {
    App::current().is_some_and(|core| core.cleanup.quitting.get())
}

/// Starts quitting. After this, knowledge edits are refused.
///
/// Returns `false` if a quit has already begun so that a second Quit flow does nothing.
pub fn begin_quit() -> bool {
    let cleanup = App::get().cleanup;
    if cleanup.quitting.get_untracked() {
        return false;
    }
    cleanup.quitting.set(true);
    true
}

/// Runs `then`, which exits, once every pending discard has finished.
///
/// The event loop keeps running in the meantime, because a large working copy can take a long time
/// to delete. Exiting earlier would end those deletions before they finish.
pub fn quit_when_idle(then: impl FnOnce() + 'static) {
    let cleanup = App::get().cleanup;
    crate::state::tasks::run(async move {
        crate::state::tasks::until(move || cleanup.pending.get() == 0).await;
        then();
    });
}
