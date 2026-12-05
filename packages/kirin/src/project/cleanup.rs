//! Working-copy cleanup without filesystem operations on the GUI thread.
use gpui_kit::*;
use kirin_application::knowledge::Knowledge;
use std::sync::Arc;

#[derive(Default)]
struct Cleanup {
    pending: Vec<Task<()>>,
    quitting: bool,
}
impl Global for Cleanup {}

pub fn init(cx: &mut App) {
    cx.set_global(Cleanup::default());
}

pub fn discard(document: Arc<Knowledge>, cx: &mut App) {
    let task = cx.background_executor().spawn(async move {
        kirin_application::project::discard(&document);
    });
    let state = cx.global_mut::<Cleanup>();
    state.pending.retain(|task| !task.is_ready());
    state.pending.push(task);
}

pub fn quitting(cx: &App) -> bool {
    cx.has_global::<Cleanup>() && cx.global::<Cleanup>().quitting
}

/// Prevent duplicate Quit flows and further knowledge edits while closing.
pub fn begin_quit(cx: &mut App) -> bool {
    let state = cx.global_mut::<Cleanup>();
    if state.quitting {
        return false;
    }
    state.quitting = true;
    true
}

/// GPUI's shutdown timeout is too short for deleting large working copies.
/// Await cleanup while the normal event loop still runs, then request shutdown.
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
