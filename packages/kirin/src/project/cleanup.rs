//! Discards project working copies off the GUI thread and delays quitting until they finish.

use gpui_kit::*;
use kirin_app::knowledge::Knowledge;
use std::sync::Arc;

#[derive(Default)]
struct Cleanup {
    pending: Vec<Task<()>>,
    quitting: bool,
}
impl Global for Cleanup {}

/// Installs the cleanup state used to delay quitting.
pub fn init(cx: &mut App) {
    cx.set_global(Cleanup::default());
}

/// Deletes the working copy of `document` on a background thread.
pub fn discard(document: Arc<Knowledge>, cx: &mut App) {
    let task = cx.background_executor().spawn(async move {
        kirin_app::project::discard(&document);
    });
    let state = cx.global_mut::<Cleanup>();
    state.pending.retain(|task| !task.is_ready());
    state.pending.push(task);
}

/// Returns `true` if the application has started quitting.
pub fn quitting(cx: &App) -> bool {
    cx.has_global::<Cleanup>() && cx.global::<Cleanup>().quitting
}

/// Marks the application as quitting.
///
/// Prevents duplicate Quit flows and further knowledge edits while closing.
///
/// # Returns
///
/// Returns `false` if a Quit flow is already in progress.
pub fn begin_quit(cx: &mut App) -> bool {
    let state = cx.global_mut::<Cleanup>();
    if state.quitting {
        return false;
    }
    state.quitting = true;
    true
}

/// Quits the application once every pending working-copy cleanup has finished.
///
/// The GPUI shutdown timeout is too short for deleting large working copies, so cleanup is
/// awaited while the normal event loop still runs.
pub fn quit_when_idle(cx: &mut App) {
    cx.spawn(async move |cx| {
        loop {
            let tasks = cx.update(|cx| std::mem::take(&mut cx.global_mut::<Cleanup>().pending));
            if tasks.is_empty() {
                cx.update(|cx| cx.quit());
                return;
            }
            for task in tasks {
                task.await;
            }
        }
    })
    .detach();
}
