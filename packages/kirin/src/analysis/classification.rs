//! Recomposing an image's program with its project's classifications and edits.
//!
//! When the baseline or the knowledge of an image changes, the driver prepares the composed view on
//! a worker ([`ClassificationRequest`]). The result is published in [`current`] for every view of
//! the image, replacing the program in each view's context. A view adopts the result
//! with [`project`]. The projection keeps the expanded padding and collapsed arrays of the view.
//!
//! A request whose inputs change in the meantime is cancelled. A result for an image that was
//! closed and reopened is never published. Snapshots that are not kept are retired.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use crate::state::reactive::{Channel, Shared};
use kirin_app::classification::{ClassificationRequest, Prepared};
use kirin_app::program_view::ProgramView;
use zgui::prelude::*;

use crate::state::App;
use crate::state::tasks;

/// Activity owner ID for classifications in the status bar.
const ACTIVITY: u64 = u64::MAX - 1;

#[derive(Default)]
struct State {
    key: Option<(u64, u64)>,
    revision: u64,
    running: bool,
    pending: Option<(u64, (u64, u64), ClassificationRequest)>,
    result: Option<Arc<Prepared>>,
}

impl Drop for State {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl State {
    fn cancel(&self) {
        if let Some((_, _, request)) = &self.pending {
            request.cancel();
        }
    }

    fn owns_request(&self, id: u64) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|(current, _, _)| *current == id)
    }
}

/// Failed classification of an image.
///
/// The views of the image show the error as a note (e.g. "Decoding at 0x0 failed: …").
#[derive(Clone, Debug)]
pub struct Failed {
    pub image: String,
    pub error: String,
}

/// Classification service. It is reached through `App::classification`.
#[derive(Copy, Clone)]
pub struct Classification {
    states: StoredValue<HashMap<String, State>, LocalStorage>,
    /// Latest composed program for each image. Views read it reactively.
    results: RwSignal<BTreeMap<String, Shared<Prepared>>, LocalStorage>,
    /// Images with a classification in progress.
    running: RwSignal<std::collections::BTreeSet<String>, LocalStorage>,
    /// Channel of failures. The views of each image show them as notes.
    pub failed: Channel<Failed>,
}

impl Classification {
    pub(crate) fn new() -> Self {
        Self {
            states: StoredValue::new_local(HashMap::new()),
            results: RwSignal::new_local(BTreeMap::new()),
            running: RwSignal::new_local(Default::default()),
            failed: Channel::new(),
        }
    }
}

fn service() -> Classification {
    App::get().classification
}

/// Returns the composed program that views of `image` should show, or `None` before one has been
/// prepared.
pub fn current(program_id: &str) -> Option<Shared<Prepared>> {
    service().results.with(|r| r.get(program_id).cloned())
}

/// Returns `true` while the classification of `image` is being prepared. This read is tracked.
pub fn running(program_id: &str) -> bool {
    service().running.with(|r| r.contains(program_id))
}

/// Returns `true` while the classification of `image` is being prepared without tracking.
pub fn running_untracked(program_id: &str) -> bool {
    service().running.with_untracked(|r| r.contains(program_id))
}

/// Builds the view that a program view adopts from `prepared`.
///
/// Any fold changes in `previous` are carried over on a worker. Without fold changes, the
/// prepared view is used as it is. Callers run one projection per view at a time. They restore the
/// navigation with `ProgramView::restore_navigation` and retire the view that they replace with
/// [`crate::state::retire::parts`].
///
/// # Returns
///
/// Returns `None` in these cases:
///
/// - A newer result replaced `prepared` in the meantime, or a classification of the image is
///   running.
/// - The baseline or the knowledge of the image changed since the call started.
/// - `still_current` returns `false`. The caller passes a check that the view's listing still
///   matches `previous` (`Arc::ptr_eq`).
pub async fn project(
    previous: ProgramView,
    prepared: Shared<Prepared>,
    still_current: impl Fn() -> bool + 'static,
) -> Option<ProgramView> {
    let mut view = prepared.view.clone();
    if !previous.listing.has_changed_folds() {
        return Some(view);
    }
    let program_id = previous.program.id.clone();
    let baseline = baseline_revision(&program_id);
    let knowledge = crate::project::knowledge::snapshot(&program_id).map(|k| k.revision());
    let expected = Arc::downgrade(&prepared.0);
    let view = zgui::reactive::blocking(move || {
        view.keep_folds(&previous);
        // Even an abandoned result must be freed off the UI thread.
        crate::state::retire::retire(crate::state::retire::parts(view.clone()));
        view
    })
    .await;
    let still = service().results.with_untracked(|r| {
        r.get(&program_id)
            .is_some_and(|result| expected.ptr_eq(&Arc::downgrade(&result.0)))
    }) && !running_untracked(&program_id)
        && baseline_revision(&program_id) == baseline
        && crate::project::knowledge::snapshot(&program_id).map(|k| k.revision()) == knowledge
        && still_current();
    still.then_some(view)
}

fn baseline_revision(program_id: &str) -> Option<u64> {
    App::get()
        .hub
        .baselines
        .with_untracked(|b| b.get(program_id).map(|b| b.view.program.revision))
}

/// Forgets the classification of `image` and cancels its worker.
///
/// Returns the snapshots of the classification. The caller drops them off the UI thread.
pub(crate) fn remove(program_id: &str) -> Option<impl Send + 'static> {
    let service = service();
    let state = service
        .states
        .try_update_value(|s| s.remove(program_id))
        .flatten();
    if let Some(state) = &state {
        state.cancel();
    }
    let result = if service
        .results
        .with_untracked(|r| r.contains_key(program_id))
    {
        let mut result = None;
        service.results.update(|r| result = r.remove(program_id));
        result
    } else {
        None
    };
    set_running(service, program_id, false);
    let parts: Vec<Arc<dyn std::any::Any + Send + Sync>> = state
        .and_then(|mut s| s.result.take())
        .into_iter()
        .map(|r| r as _)
        .chain(result.map(|r| r.0 as _))
        .collect();
    Some(parts)
}

/// Cancels all running classification workers for an orderly exit.
pub(crate) fn cancel_all() {
    service().states.with_value(|s| {
        for state in s.values() {
            state.cancel();
        }
    });
}

fn set_running(service: Classification, program_id: &str, running: bool) {
    if service.running.with_untracked(|r| r.contains(program_id)) == running {
        return;
    }
    service.running.update(|r| {
        if running {
            r.insert(program_id.to_owned());
        } else {
            r.remove(program_id);
        }
    });
    let any = service.running.with_untracked(|r| !r.is_empty());
    App::get()
        .hub
        .set_progress(ACTIVITY, any.then(|| tr!("analysis-applying-changes")));
}

/// Runs one driver step for `image`.
///
/// Starts a classification when the baseline or the knowledge changed since the last one. A running
/// classification whose inputs became stale is cancelled.
pub(crate) fn refresh(program_id: &str) {
    let app = App::get();
    let service = app.classification;
    let hub = app.hub;
    let Some(document) = crate::project::knowledge::snapshot(program_id) else {
        return;
    };
    let Some(revision) = hub
        .baselines
        .with_untracked(|b| b.get(program_id).map(|b| b.view.program.revision))
    else {
        return;
    };
    let key = (revision, document.revision());
    let busy = service.states.with_value(|s| {
        let state = s.get(program_id)?;
        if state.running {
            if let Some((_, pending_key, request)) = &state.pending
                && *pending_key != key
            {
                request.cancel();
            }
            return Some(true);
        }
        Some(state.key == Some(key))
    });
    if busy == Some(true) {
        return;
    }
    // The baseline is cloned only after the checks above, because the driver runs on every
    // selection change.
    let Some(baseline) = hub.baselines.with_untracked(|b| b.get(program_id).cloned()) else {
        return;
    };
    let request = ClassificationRequest::default();
    let request_id = kirin_app::identity::allocate();
    let Some((revision, previous)) = service.states.try_update_value(|s| {
        let state = s.entry(program_id.to_owned()).or_default();
        state.running = true;
        state.pending = Some((request_id, key, request.clone()));
        (
            state.revision.max(key.0).checked_add(1),
            state.result.clone(),
        )
    }) else {
        return;
    };
    set_running(service, program_id, true);
    let source = crate::analysis::decode::source(program_id);
    let program_id = program_id.to_owned();
    tasks::run(async move {
        let worker = request.clone();
        let result = zgui::reactive::blocking(move || {
            worker.prepare(
                source.as_deref(),
                &baseline.view,
                baseline.notes.as_ref().clone(),
                &document,
                previous.as_ref(),
                revision,
            )
        })
        .await;
        publish(&program_id, request_id, key, result);
        app.decode.wake();
    });
}

fn publish(
    program_id: &str,
    request_id: u64,
    key: (u64, u64),
    result: Result<Arc<Prepared>, String>,
) {
    let app = App::get();
    let service = app.classification;
    let hub = app.hub;
    let baseline_revision = hub
        .baselines
        .with_untracked(|b| b.get(program_id).map(|b| b.view.program.revision));
    let knowledge_revision = crate::project::knowledge::snapshot(program_id).map(|d| d.revision());
    // Only the state that started this request may publish it, because a closed and reopened image
    // may have the same revisions.
    let current = service.states.with_value(|s| {
        s.get(program_id)
            .is_some_and(|state| state.owns_request(request_id))
    });
    if !current {
        crate::state::retire::retire(result.into_iter().map(|r| r as _));
        return;
    }
    service.states.update_value(|s| {
        if let Some(state) = s.get_mut(program_id) {
            state.running = false;
            state.pending = None;
        }
    });
    set_running(service, program_id, false);
    if baseline_revision != Some(key.0) || knowledge_revision != Some(key.1) {
        // A rejected result can be as large as a published one, so it is retired off the UI thread.
        crate::state::retire::retire(result.into_iter().map(|r| r as _));
        return;
    }
    match result {
        Ok(result) => {
            let old = service
                .states
                .try_update_value(|s| {
                    let state = s.get_mut(program_id)?;
                    state.key = Some(key);
                    state.revision = state.revision.max(result.view.program.revision);
                    state.result.replace(result.clone())
                })
                .flatten();
            if let Some(old) = old {
                crate::state::retire::retire([old as _]);
            }
            let mut replaced: Vec<Arc<dyn std::any::Any + Send + Sync>> = Vec::new();
            hub.contexts.update(|contexts| {
                for context in contexts
                    .values_mut()
                    .filter(|context| context.program.id == program_id)
                {
                    replaced.push(std::mem::replace(
                        &mut context.program,
                        result.view.program.clone(),
                    ) as _);
                    replaced.push(std::mem::replace(
                        &mut context.references,
                        result.view.references.clone(),
                    ) as _);
                }
            });
            crate::state::retire::retire(replaced);
            let mut old = None;
            service
                .results
                .update(|r| old = r.insert(program_id.to_owned(), Shared::new(result)));
            if let Some(old) = old {
                crate::state::retire::retire([old.0 as _]);
            }
        }
        Err(error) => {
            let old = service
                .states
                .try_update_value(|s| {
                    let state = s.get_mut(program_id)?;
                    state.key = Some(key);
                    state.result.take()
                })
                .flatten();
            if let Some(old) = old {
                crate::state::retire::retire([old as _]);
            }
            service.failed.emit(&Failed {
                image: program_id.to_owned(),
                error,
            });
        }
    }
}

/// Calls `listener` with the error whenever classification fails for `image`.
///
/// The listener is removed when the reactive owner that called this function is cleaned up.
pub fn on_failed(program_id: String, listener: impl Fn(&str) + 'static) {
    App::get().classification.failed.listen(move |failed| {
        if failed.image == program_id {
            listener(&failed.error);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::State;

    #[test]
    fn reopening_at_the_same_revisions_does_not_own_the_previous_request() {
        let key = (7, 12);
        let old_id = kirin_app::identity::allocate();
        let new_id = kirin_app::identity::allocate();
        let mut state = State::default();
        state.pending = Some((new_id, key, Default::default()));
        assert!(!state.owns_request(old_id));
        assert!(state.owns_request(new_id));
        state.pending = None;
        assert!(!state.owns_request(new_id));
    }

    #[test]
    fn removing_classification_state_cancels_its_worker() {
        let program = kirin_core::program::sample();
        let path = std::env::temp_dir().join(format!(
            "kirin-classification-cancel-{}-{}.kirin",
            std::process::id(),
            kirin_app::identity::allocate()
        ));
        let document =
            kirin_app::knowledge::Knowledge::load_at(&program, None, path.clone()).unwrap();
        let request = kirin_app::classification::ClassificationRequest::default();
        let mut state = State::default();
        state.pending = Some((1, (0, 0), request.clone()));
        drop(state);
        assert_eq!(
            request.run(None, &program, &document).unwrap_err(),
            "Classification cancelled"
        );
        let _ = std::fs::remove_file(path);
    }
}
