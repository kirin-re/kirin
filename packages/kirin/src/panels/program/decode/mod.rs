//! Coordinates background analysis tasks across panes viewing the same image.

mod inputs;

use crate::{panel_hub, panels::program::ProgramPanel};
use gpui_kit::*;
use kirin_app::analysis::decode::{automatic_target, background::BackgroundAnalysis};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

/// Background analysis state of a program panel.
#[derive(Default)]
pub struct State {
    pub analysis: BackgroundAnalysis,
    inputs: inputs::Cache,
    running: bool,
    source: Option<PathBuf>,

    /// If true, the baseline grew from a seed the project does not have, and a fresh
    /// analysis is replacing it.
    ///
    /// This happens when a disassembly is undone.
    resetting: bool,
}

/// Returns `true` if `notes` is a different allocation than the one `previous` points to.
///
/// The weak anchor in `previous` detects copy-on-write updates without copying or comparing
/// note strings on unchanged frames. It also keeps the allocation address from being reused.
fn changed_notes(
    previous: &mut Option<std::sync::Weak<Vec<String>>>,
    notes: &std::sync::Arc<Vec<String>>,
) -> bool {
    let current = std::sync::Arc::downgrade(notes);
    if previous
        .as_ref()
        .is_some_and(|previous| previous.ptr_eq(&current))
    {
        return false;
    }
    *previous = Some(current);
    true
}

impl ProgramPanel {
    pub(super) fn retry_decode_target(&self, address: u64, cx: &App) -> Result<u64, &'static str> {
        let image = &self.view.program.image;
        let entity = panel_hub::hub(cx);
        let hub = entity.read(cx);

        if self.source().is_none() {
            return Err("Source binary unavailable");
        }
        if self
            .view
            .program
            .analysis_exclusions
            .iter()
            .any(|range| range.contains(&address))
        {
            return Err("Restore the loader mapping before retrying decoding here");
        }
        let baseline = hub
            .expanded
            .get(image)
            .map_or(&self.view.program, |e| &e.0.program);
        let function = baseline
            .function_at(address)
            .map(|function| function.start)
            .ok_or("No incomplete function at this location")?;
        if !hub
            .analysis
            .get(image)
            .is_some_and(|s| s.analysis.attempted(function))
        {
            return Err("No previous decoding attempt to retry");
        }

        // The scheduler prepares these on a worker and rejects stale program
        // or annotation snapshots. Menu construction must not parse them again.
        let prepared = inputs::current(hub, image).ok_or("Analysis state is being prepared")?;
        let input = prepared
            .result
            .as_ref()
            .map_err(|_| "Manual classifications are unavailable")?;
        automatic_target(baseline, address, &input.ranges)
    }
    pub(super) fn retry_decoding(
        &mut self,
        address: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Ok(function) = self.retry_decode_target(address, cx) else {
            return;
        };
        panel_hub::hub(cx).update(cx, |hub, _| {
            if let Some(state) = hub.analysis.get(&self.view.program.image) {
                state.analysis.retry(function);
            }
        });
        self.refresh_decoding(window, cx);
    }
    pub(super) fn refresh_decoding(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let hub = panel_hub::hub(cx);
        let image = self.view.program.image.clone();

        if !hub.read(cx).expanded.contains_key(&image) {
            hub.update(cx, |hub, _| {
                hub.expanded.insert(
                    image.clone(),
                    (self.view.clone(), std::sync::Arc::new(self.notes.clone())),
                );
            });
        }
        let notes = hub.read(cx).expanded[&image].1.clone();

        if changed_notes(&mut self.decode_notes_source, &notes) {
            self.record_decode_notes(notes.as_ref().clone());
        }
        self.refresh_classification(window, cx);
        let Some(source) = self.source().cloned() else {
            return;
        };

        // Only the active view supplies the priority hint. A pinned view must not replace the
        // navigation hint from the active view during unrelated redraws.
        let active = hub
            .read(cx)
            .sources
            .last_active
            .get(&crate::workspace::workspaces::id(window))
            .copied();
        let priority = (active == Some(self.id))
            .then(|| {
                self.view
                    .program
                    .function_at(self.view.selected_address())
                    .map(|f| f.start)
            })
            .flatten();
        hub.update(cx, |hub, _| {
            let state = hub.analysis.entry(image.clone()).or_default();

            if state.analysis.is_cancelled() {
                *state = State::default();
            }
            state.source = Some(source.clone());

            if priority.is_some() {
                state.analysis.prioritize(priority);
            }
        });
        let Some(prepared) = inputs::request(&image, cx) else {
            return;
        };
        let Ok(input) = &prepared.result else { return };
        let reset = hub.update(cx, |hub, _| {
            let state = hub.analysis.get_mut(&image).unwrap();

            if state.resetting {
                return false;
            }
            if !state.inputs.reconciled {
                state.analysis.reconcile_assertions(&input.ranges);
                state.analysis.reconcile_seeds(input.unseeded);
                state.analysis.reconcile_unmatched(input.unmatched);
                state.inputs.reconciled = true;
            }
            input.reset
        });

        if reset {
            rebuild(image, source, cx);
        } else {
            start(image, source, cx);
        }
    }
}

fn start(image: String, source: PathBuf, cx: &mut App) {
    let entity = panel_hub::hub(cx);
    entity.update(cx, |hub, cx| {
        let state = hub.analysis.get_mut(&image).unwrap();

        if state.running || state.analysis.idle() {
            return;
        }
        state.running = true;
        let analysis = state.analysis.clone();
        cx.spawn(async move |this, cx| {
            let mut checkpoint = Instant::now();
            let mut dirty = false;

            loop {
                if analysis.is_cancelled() || analysis.idle() {
                    break;
                }
                let input = this
                    .update(cx, |hub, _| {
                        if analysis.progress().paused
                            || hub.classifications.get(&image).is_some_and(|s| s.running)
                        {
                            return None;
                        }

                        // Interactive decompilation and editing have priority over the next batch.
                        if hub
                            .activity
                            .values()
                            .any(|s| s.contains("Decompil") || s.contains("Saving"))
                        {
                            return None;
                        }
                        let prepared = inputs::current(hub, &image)?;
                        let input = prepared.result.as_ref().ok()?;
                        (!input.reset).then_some(prepared)
                    })
                    .ok()
                    .flatten();
                let Some(prepared) = input else {
                    cx.background_executor()
                        .timer(Duration::from_millis(100))
                        .await;
                    continue;
                };
                let request = analysis.clone();
                let path = source.clone();
                let worker_input = prepared.clone();
                let _ = this.update(cx, |hub, cx| {
                    hub.decoding.insert(image.clone());
                    cx.notify();
                });
                let work = cx.background_executor().spawn(async move {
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
                });
                let result = work.await;
                let accepted = this
                    .update(cx, |hub, cx| {
                        if !hub
                            .analysis
                            .get(&image)
                            .is_some_and(|s| s.analysis.same_session(&analysis))
                        {
                            // A batch snapshot is as large as the program, so every
                            // snapshot that is not kept is freed off the GUI thread.
                            // Dropping it here stalls scrolling on large binaries.
                            if let Ok(batch) = result {
                                crate::retire::retire(crate::retire::parts(batch.view));
                            }
                            return false;
                        }
                        hub.decoding.remove(&image);

                        if analysis.is_cancelled() {
                            if let Ok(batch) = result {
                                crate::retire::retire(crate::retire::parts(batch.view));
                            }
                            return false;
                        }
                        match result {
                            Ok(batch) => {
                                let current = inputs::current(hub, &image);

                                if current.as_ref().is_none_or(|current| {
                                    !std::sync::Arc::ptr_eq(current, &prepared)
                                }) {
                                    analysis.reject(&batch);
                                    crate::retire::retire(crate::retire::parts(batch.view));
                                    cx.notify();
                                    return false;
                                }
                                let entry = hub.expanded.get_mut(&image).unwrap();

                                for note in batch.notes {
                                    if entry.1.len() < 100 && !entry.1.contains(&note) {
                                        std::sync::Arc::make_mut(&mut entry.1).push(note);
                                    }
                                }

                                // Free the replaced snapshot off the GUI thread. When
                                // nothing changed, free the batch snapshot instead.
                                let unused = if batch.changed {
                                    std::mem::replace(&mut entry.0, batch.view)
                                } else {
                                    batch.view
                                };
                                crate::retire::retire(crate::retire::parts(unused));
                                cx.notify();
                                batch.changed
                            }
                            Err(error) => {
                                if !analysis.progress().budget_paused {
                                    analysis.stop();
                                }
                                if let Some(entry) = hub.expanded.get_mut(&image) {
                                    std::sync::Arc::make_mut(&mut entry.1).push(error);
                                }
                                cx.notify();
                                false
                            }
                        }
                    })
                    .unwrap_or(false);
                dirty |= accepted;

                if dirty
                    && (checkpoint.elapsed() >= Duration::from_secs(10)
                        || analysis.idle()
                        || analysis.progress().paused)
                {
                    let snapshot = this
                        .update(cx, |hub, _| hub.expanded.get(&image).cloned())
                        .ok()
                        .flatten();
                    if let Some((view, notes)) = snapshot {
                        let path = source.clone();
                        let saved = cx
                            .background_executor()
                            .spawn(async move {
                                kirin_app::analysis::decode::background::checkpoint(
                                    &view.program,
                                    path,
                                    notes.as_ref().clone(),
                                )
                            })
                            .await;
                        if let Err(error) = saved {
                            let _ = this.update(cx, |hub, cx| {
                                if let Some(entry) = hub.expanded.get_mut(&image) {
                                    let note =
                                        format!("Analysis checkpoint could not be saved: {error}");
                                    if !entry.1.contains(&note) {
                                        std::sync::Arc::make_mut(&mut entry.1).push(note);
                                    }
                                }
                                cx.notify();
                            });
                        }
                    }
                    dirty = false;
                    checkpoint = Instant::now();
                }

                // Coalesce publications and give UI and decompiler work a chance to run.
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
            }
            let _ = this.update(cx, |hub, cx| {
                if let Some(state) = hub.analysis.get_mut(&image)
                    && state.analysis.same_session(&analysis)
                {
                    hub.decoding.remove(&image);
                    state.running = false;
                }
                cx.notify();
            });
        })
        .detach();
    });
}

/// Replaces a baseline that grew from a dropped seed with a fresh analysis.
///
/// The remaining seeds grow again from the new baseline. The new baseline has a later
/// revision, so work on the old baseline is rejected.
fn rebuild(image: String, source: PathBuf, cx: &mut App) {
    let entity = panel_hub::hub(cx);
    let program = entity.update(cx, |hub, cx| {
        let state = hub.analysis.get_mut(&image)?;
        state.resetting = true;
        state.analysis.cancel();

        // Views show analysis as running until the rebuild finishes.
        hub.decoding.insert(image.clone());
        cx.notify();
        Some(hub.expanded.get(&image)?.0.program.clone())
    });
    let Some(program) = program else {
        return;
    };
    let path = source.clone();
    let work = cx.background_executor().spawn(async move {
        kirin_app::analysis::open::OpenRequest::default()
            .reanalyze(&program, &path)
            .and_then(|opened| opened.prepare())
    });
    cx.spawn(async move |cx| {
        let result = work.await;
        entity.update(cx, |hub, cx| {
            cx.notify();

            if !hub.analysis.get(&image).is_some_and(|s| s.resetting) {
                return;
            }
            hub.decoding.remove(&image);

            match result {
                Ok(prepared) => {
                    if let Some((view, notes)) = hub.expanded.insert(
                        image.clone(),
                        (prepared.view, std::sync::Arc::new(prepared.notes)),
                    ) {
                        crate::retire::retire(crate::retire::parts(view));
                        crate::retire::retire([notes as _]);
                    }
                    hub.analysis.insert(
                        image,
                        State {
                            source: Some(source),
                            ..State::default()
                        },
                    );
                }

                // The state stays resetting. The old baseline remains, without automatic
                // analysis, until the program is reopened.
                Err(error) => {
                    if let Some(entry) = hub.expanded.get_mut(&image) {
                        std::sync::Arc::make_mut(&mut entry.1)
                            .push(format!("Analysis could not be rebuilt: {error}"));
                    }
                }
            }
        });
    })
    .detach();
}

/// Publishes `view` as the baseline of `image`, replacing the baseline its views show.
///
/// Used for a program that is analyzed after it was loaded. Background analysis of the old
/// baseline stops, and a new session starts from `view`.
pub fn replace_baseline(
    hub: &mut panel_hub::PanelHub,
    image: &str,
    view: kirin_app::program_view::ProgramView,
    notes: Vec<String>,
    source: PathBuf,
    _cx: &mut Context<panel_hub::PanelHub>,
) {
    if let Some(state) = hub.analysis.get(image) {
        state.analysis.cancel();
    }
    hub.decoding.remove(image);

    if let Some(old) = hub
        .expanded
        .insert(image.to_owned(), (view, std::sync::Arc::new(notes)))
    {
        crate::retire::retire(crate::retire::parts(old.0));
        crate::retire::retire([old.1 as _]);
    }
    hub.analysis.insert(
        image.to_owned(),
        State {
            source: Some(source),
            ..State::default()
        },
    );
}

/// Cancels the analysis of `image` when no panel shows it any more.
pub fn cancel_unused(image: &str, cx: &mut App) {
    let snapshot = panel_hub::hub(cx).update(cx, |hub, _| {
        if hub.contexts.values().any(|c| c.program.image == image) {
            return None;
        }
        let state = hub.analysis.remove(image);

        if let Some(state) = &state {
            state.analysis.cancel();
        }
        hub.decoding.remove(image);
        let classification = hub.classifications.remove(image);

        if let Some(classification) = &classification {
            classification.cancel();
        }
        let expanded = hub.expanded.remove(image);
        Some((expanded, state.and_then(|s| s.source), classification))
    });

    if let Some((expanded, source, classification)) = snapshot {
        cx.background_executor()
            .spawn(async move {
                drop(classification);

                if let (Some((view, notes)), Some(source)) = (&expanded, source) {
                    let _ = kirin_app::analysis::decode::background::checkpoint(
                        &view.program,
                        source,
                        notes.as_ref().clone(),
                    );
                }
                drop(expanded);
            })
            .detach();
    }
}

/// Flushes accepted snapshots and stops subprocesses during an orderly application exit.
pub fn shutdown(cx: &mut App) -> Task<()> {
    let entity = panel_hub::hub(cx);
    let snapshots = entity.update(cx, |hub, _| {
        for state in hub.analysis.values() {
            state.analysis.cancel();
        }
        for state in hub.classifications.values() {
            state.cancel();
        }
        hub.expanded
            .iter()
            .filter_map(|(image, (view, notes))| {
                let source = hub.analysis.get(image)?.source.clone()?;
                Some((view.program.clone(), source, notes.clone()))
            })
            .collect::<Vec<_>>()
    });
    cx.background_executor().spawn(async move {
        for (program, source, notes) in snapshots {
            if let Err(error) = kirin_app::analysis::decode::background::checkpoint(
                &program,
                source,
                notes.as_ref().clone(),
            ) {
                log::warn!(target: "kirin::ui", "Could not checkpoint analysis on exit: {error}");
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::changed_notes;
    use std::sync::Arc;

    #[test]
    fn note_tracking_detects_unique_and_shared_updates_but_skips_unchanged_frames() {
        let mut notes = Arc::new(vec!["first".to_owned()]);
        let mut previous = None;
        assert!(changed_notes(&mut previous, &notes));
        assert!(!changed_notes(&mut previous, &notes));

        // A weak observer must see mutation even without another strong owner.
        Arc::make_mut(&mut notes).push("second".to_owned());
        assert!(changed_notes(&mut previous, &notes));
        assert!(!changed_notes(&mut previous, &notes));
        let old = notes.clone();
        Arc::make_mut(&mut notes)[0] = "replacement".to_owned();
        assert!(changed_notes(&mut previous, &notes));
        assert_eq!(old[0], "first");
        let replacement = Arc::new(notes.as_ref().clone());
        assert!(changed_notes(&mut previous, &replacement));
        assert!(!changed_notes(&mut previous, &replacement));
    }
}
