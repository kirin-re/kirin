//! Background decoding with one session per image.
//!
//! All views of the image use that session.
//!
//! A program view passes the first baseline of its program to [`adopt`]. From then on, the service
//! runs on its own and reads shared state in the hub (`baselines`, `projects`, `contexts`, and
//! `sources`):
//!
//! 1. It prepares scheduler inputs on a worker whenever the baseline or the knowledge changes.
//! 2. It brings the session up to date with those inputs and starts one batch loop per image.
//! 3. It publishes each accepted batch in `hub.baselines` as the new baseline of the image.
//!
//! The selected function in each window's active view is decoded first. Views pick up new
//! baselines from `hub.baselines` after [`crate::analysis::classification`] has combined them
//! with the project's edits.
//!
//! Interactive work takes priority over the next batch. The loop waits while decoding is paused,
//! while the image is being classified, and while anything is decompiling or saving. Results from
//! an old or cancelled session, or from inputs that are no longer current, are discarded. Snapshots
//! that are not kept are freed on a background thread by [`crate::state::retire`].

mod inputs;

use std::collections::HashMap;
use std::future::Future;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use crate::state::hub::{Baseline, Hub};
use kirin_app::analysis::decode::automatic_target;
use kirin_app::analysis::decode::background::{BackgroundAnalysis, Batch, Progress};
use kirin_app::program_view::ProgramView;
use kirin_core::{note::Note, program::Program};
use zgui::prelude::*;

use crate::state::App;
use crate::state::tasks;

//
// MARK: Service state
//

/// Atomic counter that allocates a notification owner ID for each image's decoding session.
///
/// The counter starts at 2^56, disjoint from panel IDs, `RUNS` (2^48), and `export_signatures`
/// (2^62).
static ACTIVITIES: AtomicU64 = AtomicU64::new(1 << 56);

fn next_activity() -> u64 {
    ACTIVITIES.fetch_add(1, Ordering::Relaxed)
}

/// Background decoding state for one image.
struct ImageState {
    /// Notification owner key used for this image's decoding progress item.
    activity: u64,
    /// Session that runs decoding batches for the image.
    analysis: BackgroundAnalysis,
    inputs: inputs::Cache,
    /// If true, the image's batch loop is running.
    running: bool,
    /// If true, a decoding batch is currently executing inside `run_batch`.
    batch_active: bool,
    /// File that the engine reads for the image.
    source: Option<PathBuf>,
    /// If true, a fresh analysis replaces the baseline.
    ///
    /// The old baseline was decoded from a seed that the project no longer has (e.g. an undone
    /// disassembly).
    resetting: bool,
    /// If true, the baseline came from the on-disk analysis cache and its initial background
    /// pass has not finished yet.
    restoring_cache: bool,
}

impl Default for ImageState {
    fn default() -> Self {
        Self {
            activity: next_activity(),
            analysis: BackgroundAnalysis::default(),
            inputs: inputs::Cache::default(),
            running: false,
            batch_active: false,
            source: None,
            resetting: false,
            restoring_cache: false,
        }
    }
}

/// Clears the notification owned by `activity` on the UI thread.
fn clear_activity(activity: u64) {
    if let Some(app) = App::current() {
        app.notifications.clear(activity);
    }
}

/// Stops a batch progress poller when dropped, even if the enclosing future is cancelled early.
struct PollerStop(std::rc::Rc<std::cell::Cell<bool>>);

impl Drop for PollerStop {
    fn drop(&mut self) {
        self.0.set(true);
    }
}

/// Background decoding service. It is reached through `App::decode`.
#[derive(Copy, Clone)]
pub struct Decode {
    hub: Hub,
    states: StoredValue<HashMap<String, ImageState>, LocalStorage>,
    /// Counter incremented when asynchronous work finished so that the driver looks again.
    tick: RwSignal<u64, LocalStorage>,
    /// Counter incremented when progress may have changed. The status bar tracks it.
    progress_tick: RwSignal<u64, LocalStorage>,
}

impl Decode {
    pub(crate) fn new(hub: Hub) -> Self {
        Self {
            hub,
            states: StoredValue::new_local(HashMap::new()),
            tick: RwSignal::new_local(0),
            progress_tick: RwSignal::new_local(0),
        }
    }

    /// Wakes the driver to re-evaluate decoding state.
    pub(crate) fn wake(self) {
        self.tick.update(|t| *t += 1);
        self.progress_tick.update(|t| *t += 1);
    }

    /// Tracks `tick` in addition to the shared state that the driver reads.
    pub(crate) fn track(self) {
        self.tick.track();
    }

    /// Returns the inputs for the next batch of `image`, or `None` if a batch cannot run right now.
    ///
    /// A batch waits while decoding is paused, while a classification of the image is prepared,
    /// while interactive work runs, and while its inputs are being prepared or need a rebuild.
    fn batch_inputs(
        self,
        program_id: &str,
        analysis: &BackgroundAnalysis,
    ) -> Option<Arc<kirin_app::analysis::decode::inputs::Prepared>> {
        if analysis.progress().paused
            || crate::analysis::classification::running_untracked(program_id)
        {
            return None;
        }
        // Interactive decompiling and editing take priority over the next batch.
        if interactive(self.hub) {
            return None;
        }
        let prepared = self.current_inputs(program_id)?;
        let input = prepared.result.as_ref().ok()?;
        (!input.reset).then_some(prepared)
    }

    fn with_state<T>(self, program_id: &str, f: impl FnOnce(&mut ImageState) -> T) -> Option<T> {
        self.states
            .try_update_value(|s| s.get_mut(program_id).map(f))
            .flatten()
    }

    /// Publishes the result of a batch if it belongs to the current session and current inputs.
    ///
    /// Returns `true` if the baseline changed.
    fn accept(
        self,
        program_id: &str,
        analysis: &BackgroundAnalysis,
        prepared: &Arc<kirin_app::analysis::decode::inputs::Prepared>,
        result: Result<Batch, String>,
    ) -> bool {
        let hub = self.hub;
        let same = self
            .with_state(program_id, |state| state.analysis.same_session(analysis))
            .unwrap_or(false);
        // The snapshot of a batch is as large as the program, so snapshots that are not kept are
        // freed on a background thread instead of on the UI thread.
        if same {
            set_decoding(hub, program_id, false);
        }
        if !same || analysis.is_cancelled() {
            if let Ok(Batch {
                view: Some(view), ..
            }) = result
            {
                crate::state::retire::retire(crate::state::retire::parts(view));
            }
            return false;
        }
        match result {
            Ok(batch) => {
                let current = self.current_inputs(program_id);
                if current
                    .as_ref()
                    .is_none_or(|current| !Arc::ptr_eq(current, prepared))
                {
                    analysis.reject(&batch);
                    if let Some(view) = batch.view {
                        crate::state::retire::retire(crate::state::retire::parts(view));
                    }
                    return false;
                }
                let changed = batch.view.is_some();
                let mut unused = None;
                hub.baselines.update(|b| {
                    let Some(entry) = b.get_mut(program_id) else {
                        unused = batch.view;
                        return;
                    };
                    for note in batch.notes {
                        if entry.notes.len() < 100 && !entry.notes.contains(&note) {
                            Arc::make_mut(&mut entry.notes).push(note);
                        }
                    }
                    // The replaced snapshot is freed off the UI thread.
                    unused = batch
                        .view
                        .map(|view| std::mem::replace(&mut entry.view, view));
                });
                if let Some(view) = unused {
                    crate::state::retire::retire(crate::state::retire::parts(view));
                }
                changed
            }
            Err(error) => {
                if !analysis.progress().budget_paused {
                    analysis.stop();
                }
                add_note(hub, program_id, Note::AnalysisStopped { reason: error });
                false
            }
        }
    }
}

fn decode() -> Decode {
    App::get().decode
}

//
// MARK: Service interface
//

/// Publishes `view` as the first baseline of its image and records the file that the engine reads
/// for it.
///
/// Keeps the existing baseline if background work already published one. A program view calls this
/// when it opens and when it learns its source file. Decoding starts from this baseline.
pub fn adopt(view: &ProgramView, notes: &[Note], source: Option<PathBuf>) {
    let decode = decode();
    let program_id = view.program.id.clone();
    if !decode
        .hub
        .baselines
        .with_untracked(|b| b.contains_key(&program_id))
    {
        decode.hub.baselines.update(|b| {
            b.insert(
                program_id.clone(),
                Baseline {
                    view: view.clone(),
                    notes: Arc::new(notes.to_vec()),
                },
            );
        });
    }
    if let Some(source) = source {
        set_source(&program_id, source);
    }
}

/// Marks `image` as restoring from the on-disk analysis cache for its initial background pass.
pub fn mark_cached(program_id: &str) {
    decode().states.update_value(|s| {
        s.entry(program_id.to_owned()).or_default().restoring_cache = true;
    });
}

/// Records the file that the engine reads for `image`. For a member of a static library, this is
/// the archive.
pub fn set_source(program_id: &str, source: PathBuf) {
    let decode = decode();
    let changed = decode.states.try_update_value(|s| {
        let state = s.entry(program_id.to_owned()).or_default();
        let changed = state.source.as_ref() != Some(&source);
        state.source = Some(source);
        changed
    });
    if changed == Some(true) {
        decode.wake();
    }
}

/// Returns the file that the engine reads for `image`, or `None` until it is known.
///
/// Prefers the file reported by a view, or falls back to the file stored in the project.
pub fn source(program_id: &str) -> Option<PathBuf> {
    let app = App::get();
    app.decode
        .states
        .with_value(|s| s.get(program_id).and_then(|s| s.source.clone()))
        .or_else(|| {
            app.hub.projects.with_untracked(|p| {
                p.get(program_id)
                    .and_then(|s| s.program(program_id)?.source.clone())
            })
        })
}

/// Returns `true` if `image` has a background session whose loop is running now.
pub fn running(program_id: &str) -> bool {
    decode().progress_tick.track();
    decode()
        .states
        .with_value(|s| s.get(program_id).is_some_and(|s| s.running))
}

/// Returns the start of the function that Retry function decoding would decode again at `address`.
///
/// `program` is the view's program, which includes the user's analysis exclusions.
///
/// # Returns
///
/// Returns `None` in these cases:
///
/// - The program's binary is not available.
/// - `address` is excluded from analysis because the user edited the memory regions.
/// - No function contains `address`.
/// - Decoding never attempted that function.
/// - [`automatic_target`] rejects the function, for example because it is complete.
/// - Analysis inputs are not prepared yet, or the classifications could not be read.
pub fn retry_decode_target(program: &Program, address: u64) -> Option<u64> {
    let decode = decode();
    decode.tick.track();
    let program_id = &program.id;
    source(program_id)?;
    let attempted_of = decode
        .states
        .with_value(|s| s.get(program_id).map(|s| s.analysis.clone()));
    if program
        .analysis_exclusions
        .iter()
        .any(|range| range.contains(&address))
    {
        return None;
    }
    let baseline = decode
        .hub
        .baselines
        .with(|b| b.get(program_id).map(|b| b.view.program.clone()));
    let baseline = baseline.as_deref().unwrap_or(program);
    let function = baseline.function_at(address)?.start;
    if !attempted_of.is_some_and(|analysis| analysis.attempted(function)) {
        return None;
    }
    // The driver prepares these inputs on a worker and rejects stale snapshots. This menu reads the
    // prepared inputs instead of parsing the knowledge again.
    let prepared = decode.current_inputs(program_id)?;
    let input = prepared.result.as_ref().ok()?;
    automatic_target(baseline, address, &input.ranges).ok()
}

/// Decodes the function at `address` again ahead of other work. Retry function decoding uses this.
pub fn retry_decoding(program: &Program, address: u64) {
    let Some(function) = retry_decode_target(program, address) else {
        return;
    };
    let decode = decode();
    decode.with_state(&program.id, |state| state.analysis.retry(function));
    decode.wake();
}

/// Returns `true` if `notes` changed since the last call with `previous`, and updates `previous`.
///
/// The check compares a `Weak` anchor instead of the notes, so it detects copy-on-write updates
/// without copying or comparing the strings. Holding a `Weak` also prevents the address of the
/// allocation from being reused while `previous` contains it.
///
/// A view that merges the notes of an image passes its anchor and the baseline notes.
pub fn changed_notes(previous: &mut Option<Weak<Vec<Note>>>, notes: &Arc<Vec<Note>>) -> bool {
    let current = Arc::downgrade(notes);
    if previous
        .as_ref()
        .is_some_and(|previous| previous.ptr_eq(&current))
    {
        return false;
    }
    *previous = Some(current);
    true
}

/// Publishes `view` as the baseline of `image` and replaces the baseline that its views show.
///
/// This is used when a program is analyzed after it was loaded. Background decoding of the old
/// baseline stops, and a new session starts from this baseline.
pub fn replace_baseline(
    program_id: &str,
    view: ProgramView,
    notes: Vec<Note>,
    source: PathBuf,
    from_cache: bool,
) {
    let decode = decode();
    let old = decode
        .states
        .try_update_value(|s| s.remove(program_id))
        .flatten();
    if let Some(old) = old {
        old.analysis.cancel();
        clear_activity(old.activity);
    }
    set_decoding(decode.hub, program_id, false);
    let mut replaced = None;
    decode.hub.baselines.update(|b| {
        replaced = b.insert(
            program_id.to_owned(),
            Baseline {
                view,
                notes: Arc::new(notes),
            },
        );
    });
    if let Some(old) = replaced {
        crate::state::retire::retire(crate::state::retire::parts(old.view));
        crate::state::retire::retire([old.notes as _]);
    }
    decode.states.update_value(|s| {
        s.insert(
            program_id.to_owned(),
            ImageState {
                source: Some(source),
                restoring_cache: from_cache,
                ..ImageState::default()
            },
        );
    });
    decode.wake();
}

/// Stops background work on `image` once no view shows it, and saves what the work found.
///
/// A program view calls this after removing its context from `hub.contexts`.
pub fn cancel_unused(program_id: &str) {
    let app = App::get();
    let decode = app.decode;
    if decode
        .hub
        .contexts
        .with_untracked(|c| c.values().any(|c| c.program.id == program_id))
    {
        return;
    }
    let state = decode
        .states
        .try_update_value(|s| s.remove(program_id))
        .flatten();
    if let Some(state) = &state {
        state.analysis.cancel();
        clear_activity(state.activity);
    }
    decode.wake();
    set_decoding(decode.hub, program_id, false);
    let classification = crate::analysis::classification::remove(program_id);
    let mut baseline = None;
    decode
        .hub
        .baselines
        .update(|b| baseline = b.remove(program_id));
    let source = state.as_ref().and_then(|s| s.source.clone());
    tasks::run(async move {
        zgui::reactive::blocking(move || {
            drop(classification);
            if let (Some(baseline), Some(source)) = (&baseline, source) {
                let _ = kirin_app::analysis::open::save_cache(
                    &baseline.view.program,
                    &source,
                    &baseline.notes,
                );
            }
            drop(baseline);
            drop(state);
        })
        .await;
    });
}

/// Stops every session and classification and saves the accepted snapshots for an orderly exit.
///
/// Resolves once the snapshots are saved.
pub fn shutdown() -> impl Future<Output = ()> {
    let app = App::get();
    let decode = app.decode;
    decode.states.with_value(|s| {
        for state in s.values() {
            state.analysis.cancel();
        }
    });
    decode.wake();
    crate::analysis::classification::cancel_all();
    let snapshots = decode.hub.baselines.with_untracked(|b| {
        b.iter()
            .filter_map(|(program_id, baseline)| {
                let source = decode
                    .states
                    .with_value(|s| s.get(program_id).and_then(|s| s.source.clone()))?;
                Some((
                    baseline.view.program.clone(),
                    source,
                    baseline.notes.clone(),
                ))
            })
            .collect::<Vec<_>>()
    });
    async move {
        zgui::reactive::blocking(move || {
            for (program, source, notes) in snapshots {
                if let Err(error) = kirin_app::analysis::open::save_cache(&program, &source, &notes) {
                    log::warn!(target: "kirin::ui", "Could not checkpoint analysis on exit: {error}");
                }
            }
        })
        .await;
    }
}

//
// MARK: Driver
//

/// Runs one driver step for an image that a view shows.
///
/// Prepares inputs, reconciles them with the session, and starts its loop or a rebuild. `priority`
/// is the start of the function shown in the image's active view, and that function is
/// decoded first.
pub(crate) fn refresh(program_id: &str, priority: Option<u64>) {
    let app = App::get();
    let decode = app.decode;
    let missing = decode.states.with_value(|s| !s.contains_key(program_id));
    if missing {
        // The project stores the source file for each program.
        let Some(source) = app.hub.projects.with_untracked(|p| {
            p.get(program_id)
                .and_then(|s| s.program(program_id)?.source.clone())
        }) else {
            return;
        };
        decode.states.update_value(|s| {
            s.insert(
                program_id.to_owned(),
                ImageState {
                    source: Some(source),
                    ..ImageState::default()
                },
            );
        });
    }
    let Some(source) = decode.with_state(program_id, |state| {
        if state.analysis.is_cancelled() {
            if !state.resetting {
                clear_activity(state.activity);
            }
            // A rebuild in flight keeps its `resetting` mark so that it is not started again in the
            // meantime.
            *state = ImageState {
                activity: state.activity,
                source: state.source.take(),
                resetting: state.resetting,
                ..ImageState::default()
            };
        }
        if priority.is_some() {
            state.analysis.prioritize(priority);
        }
        state.source.clone()
    }) else {
        return;
    };
    let Some(source) = source else {
        return;
    };
    let Some(prepared) = decode.request_inputs(program_id) else {
        return;
    };
    let Ok(input) = &prepared.result else {
        return;
    };
    let reset = decode.with_state(program_id, |state| {
        if state.resetting {
            return None;
        }
        if !state.inputs.reconciled {
            state.analysis.reconcile_assertions(&input.ranges);
            state.analysis.reconcile_seeds(input.unseeded);
            state.analysis.reconcile_unmatched(input.unmatched);
            state.inputs.reconciled = true;
        }
        Some(input.reset)
    });
    match reset.flatten() {
        Some(true) => rebuild(program_id.to_owned(), source),
        Some(false) => start(program_id.to_owned(), source),
        None => {}
    }
}

/// Returns `true` while a decompiler panel decompiles or saves an edit.
fn interactive(hub: Hub) -> bool {
    hub.decompiler_busy.with_untracked(|busy| !busy.is_empty())
}

//
// MARK: Batch loop
//

fn start(program_id: String, source: PathBuf) {
    let app = App::get();
    let decode = app.decode;
    let hub = decode.hub;
    let Some(analysis) = decode.with_state(&program_id, |state| {
        if state.running || state.analysis.idle() {
            return None;
        }
        state.running = true;
        Some(state.analysis.clone())
    }) else {
        return;
    };
    let Some(analysis) = analysis else {
        return;
    };
    decode.progress_tick.update(|t| *t += 1);
    tasks::run(async move {
        let mut checkpoint = Instant::now();
        let mut dirty = false;
        loop {
            if analysis.is_cancelled() || analysis.idle() {
                break;
            }
            let Some(prepared) = decode.batch_inputs(&program_id, &analysis) else {
                sync_progress(decode, &program_id);
                // Each condition that blocks a batch has a signal that changes with that state:
                // `wake` for the session and its inputs, the activity for interactive work, and the
                // classification service for its own runs.
                let (program_id, analysis) = (program_id.clone(), analysis.clone());
                tasks::until(move || {
                    decode.track();
                    hub.decompiler_busy.track();
                    crate::analysis::classification::running(&program_id);
                    analysis.is_cancelled()
                        || analysis.idle()
                        || decode.batch_inputs(&program_id, &analysis).is_some()
                })
                .await;
                continue;
            };
            decode.with_state(&program_id, |state| {
                if state.analysis.same_session(&analysis) {
                    state.batch_active = true;
                }
            });
            set_decoding(hub, &program_id, true);
            sync_progress(decode, &program_id);
            let (request, path, worker_input) =
                (analysis.clone(), source.clone(), prepared.clone());
            let batch_done = std::rc::Rc::new(std::cell::Cell::new(false));
            let _stop_poller = PollerStop(batch_done.clone());
            let poller_done = batch_done;
            let poller_image = program_id.clone();
            tasks::run(async move {
                loop {
                    tasks::sleep(Duration::from_millis(200)).await;
                    if poller_done.get() {
                        break;
                    }
                    sync_progress(decode, &poller_image);
                }
            });
            let result = zgui::reactive::blocking(move || {
                let input = worker_input
                    .result
                    .as_ref()
                    .expect("validated scheduler inputs");
                request.run_batch(
                    &path,
                    &worker_input.baseline,
                    &input.ranges,
                    &input.seeds,
                    &input.created,
                )
            })
            .await;
            drop(_stop_poller);
            decode.with_state(&program_id, |state| {
                if state.analysis.same_session(&analysis) {
                    state.batch_active = false;
                }
            });
            let accepted = decode.accept(&program_id, &analysis, &prepared, result);
            sync_progress(decode, &program_id);
            decode.wake();
            dirty |= accepted;
            if dirty
                && (checkpoint.elapsed() >= Duration::from_secs(10)
                    || analysis.idle()
                    || analysis.progress().paused)
            {
                let snapshot = hub
                    .baselines
                    .with_untracked(|b| b.get(&program_id).cloned());
                if let Some(baseline) = snapshot {
                    let path = source.clone();
                    let saved = zgui::reactive::blocking(move || {
                        kirin_app::analysis::open::save_cache(
                            &baseline.view.program,
                            &path,
                            &baseline.notes,
                        )
                    })
                    .await;
                    if let Err(error) = saved {
                        add_note(hub, &program_id, Note::CacheNotSaved { reason: error });
                    }
                }
                dirty = false;
                checkpoint = Instant::now();
            }
            // Publications are coalesced so that interface and decompiler work can run.
            tasks::sleep(Duration::from_millis(100)).await;
        }
        let same = decode.with_state(&program_id, |state| {
            let same = state.analysis.same_session(&analysis);
            if same {
                state.running = false;
                state.batch_active = false;
                state.restoring_cache = false;
            }
            same
        });
        if same == Some(true) {
            set_decoding(hub, &program_id, false);
            sync_progress(decode, &program_id);
        }
        decode.wake();
    });
}

/// Publishes or clears the background decoding progress notification for `image`.
fn sync_progress(decode: Decode, program_id: &str) {
    let snapshot = decode.with_state(program_id, |state| {
        (
            state.activity,
            state.analysis.progress(),
            state.analysis.idle(),
            state.running,
            state.batch_active,
            state.resetting,
            state.restoring_cache,
        )
    });
    let Some((activity, progress, idle, running, batch_active, resetting, restoring_cache)) =
        snapshot
    else {
        return;
    };
    let program = decode.hub.baselines.with_untracked(|b| {
        b.get(program_id).map(|entry| {
            (
                entry.view.program.name.clone(),
                entry.view.program.analysis.is_some(),
            )
        })
    });
    let analyzed = program.as_ref().is_some_and(|(_, analyzed)| *analyzed);
    let Progress {
        completed,
        total,
        paused,
        budget_paused,
        ..
    } = progress;
    let waiting_empty = !batch_active && !paused && total == 0;
    if !resetting && (!analyzed || idle || !running || waiting_empty) {
        clear_activity(activity);
        return;
    }
    let message = if budget_paused {
        tr!("status-analysis-memory-paused")
    } else if paused {
        tr!("status-paused-progress", done = completed, total = total)
    } else if resetting {
        tr!("status-analysis-preparing")
    } else if total == 0 {
        if restoring_cache {
            tr!("status-analysis-restoring-cache")
        } else {
            tr!("status-analysis-preparing")
        }
    } else {
        tr!("status-decoding-progress", done = completed, total = total)
    };
    let source = program.map(|(name, _)| name);
    let fraction = (!resetting && total > 0).then_some((completed as u64, total as u64));
    let actions = if resetting {
        Vec::new()
    } else {
        let label = if budget_paused {
            tr!("status-resume-past-limit")
        } else if paused {
            tr!("status-resume-analysis")
        } else {
            tr!("status-pause-analysis")
        };
        let program_id = program_id.to_owned();
        vec![crate::widgets::notifications::NotificationAction {
            label,
            on_click: std::rc::Rc::new(move || toggle_pause(&program_id)),
        }]
    };
    App::get()
        .notifications
        .set_progress(activity, None, source, message, fraction, actions);
}

/// Pauses or resumes background decoding of `image`.
///
/// Resuming past the memory limit lets analysis run for one more step. A step is a twentieth of the
/// machine memory, and at least 1 GiB.
pub fn toggle_pause(program_id: &str) {
    let decode = decode();
    decode.with_state(program_id, |state| state.analysis.toggle_pause());
    decode.wake();
    sync_progress(decode, program_id);
}

/// Marks `image` as decoding or not and writes only on a change.
fn set_decoding(hub: Hub, program_id: &str, decoding: bool) {
    if hub.decoding.with_untracked(|d| d.contains(program_id)) == decoding {
        return;
    }
    hub.decoding.update(|d| {
        if decoding {
            d.insert(program_id.to_owned());
        } else {
            d.remove(program_id);
        }
    });
}

/// Adds `note` to the baseline of `image` if the baseline exists and does not have it yet.
fn add_note(hub: Hub, program_id: &str, note: Note) {
    let present = hub.baselines.with_untracked(|b| {
        b.get(program_id)
            .is_none_or(|entry| entry.notes.contains(&note))
    });
    if present {
        return;
    }
    hub.baselines.update(|b| {
        if let Some(entry) = b.get_mut(program_id) {
            Arc::make_mut(&mut entry.notes).push(note);
        }
    });
}

/// Replaces a baseline built from a dropped seed with a fresh analysis.
///
/// Decoding then resumes from the remaining seeds. The fresh analysis has a later revision
/// than the old baseline, so batches computed from the old baseline are rejected.
fn rebuild(program_id: String, source: PathBuf) {
    let app = App::get();
    let decode = app.decode;
    let hub = decode.hub;
    let started = decode.with_state(&program_id, |state| {
        state.resetting = true;
        state.analysis.cancel();
    });
    if started.is_none() {
        return;
    }
    decode.wake();
    // The image is shown as running analysis in the meantime.
    set_decoding(hub, &program_id, true);
    sync_progress(decode, &program_id);
    let Some(program) = hub
        .baselines
        .with_untracked(|b| b.get(&program_id).map(|b| b.view.program.clone()))
    else {
        return;
    };
    tasks::run(async move {
        let path = source.clone();
        let result = zgui::reactive::blocking(move || {
            kirin_app::analysis::open::OpenRequest::default()
                .reanalyze(&program, &path)
                .and_then(|opened| opened.prepare())
        })
        .await;
        let resetting = decode
            .with_state(&program_id, |state| state.resetting)
            .unwrap_or(false);
        if !resetting {
            return;
        }
        set_decoding(hub, &program_id, false);
        if let Some(activity) = decode.with_state(&program_id, |state| state.activity) {
            clear_activity(activity);
        }
        match result {
            Ok(prepared) => {
                let mut old = None;
                hub.baselines.update(|b| {
                    old = b.insert(
                        program_id.clone(),
                        Baseline {
                            view: prepared.view,
                            notes: Arc::new(prepared.notes),
                        },
                    );
                });
                if let Some(old) = old {
                    crate::state::retire::retire(crate::state::retire::parts(old.view));
                    crate::state::retire::retire([old.notes as _]);
                }
                decode.states.update_value(|s| {
                    let activity = s
                        .get(&program_id)
                        .map_or_else(next_activity, |state| state.activity);
                    s.insert(
                        program_id.clone(),
                        ImageState {
                            activity,
                            source: Some(source),
                            ..ImageState::default()
                        },
                    );
                });
            }
            // The image remains in the resetting state. Its old baseline remains without automatic
            // analysis until the program is reopened.
            Err(error) => add_note(hub, &program_id, Note::RebuildFailed { reason: error }),
        }
        decode.wake();
    });
}

#[cfg(test)]
mod tests {
    use super::changed_notes;
    use kirin_core::note::Note;
    use std::sync::Arc;

    #[test]
    fn note_tracking_detects_unique_and_shared_updates_but_skips_unchanged_frames() {
        let note = |text: &str| Note::Engine(text.to_owned());
        let mut notes = Arc::new(vec![note("first")]);
        let mut previous = None;
        assert!(changed_notes(&mut previous, &notes));
        assert!(!changed_notes(&mut previous, &notes));
        // A weak observer must detect a mutation even without another strong owner.
        Arc::make_mut(&mut notes).push(note("second"));
        assert!(changed_notes(&mut previous, &notes));
        assert!(!changed_notes(&mut previous, &notes));
        let old = notes.clone();
        Arc::make_mut(&mut notes)[0] = note("replacement");
        assert!(changed_notes(&mut previous, &notes));
        assert_eq!(old[0], note("first"));
        let replacement = Arc::new(notes.as_ref().clone());
        assert!(changed_notes(&mut previous, &replacement));
        assert!(!changed_notes(&mut previous, &replacement));
    }
}
