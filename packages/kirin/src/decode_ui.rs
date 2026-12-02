//! Coordinates background analysis tasks across panes viewing the same image.
use crate::{panel_hub, program_panel::ProgramPanel};
use gpui_kit::*;
use kirin_application::decode::{
    automatic_target, background::BackgroundAnalysis, undecoded_function,
};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};
#[derive(Default)]
pub struct State {
    pub analysis: BackgroundAnalysis,
    running: bool,
    source: Option<PathBuf>,
    /// The baseline grew from a seed the project no longer has (an undone
    /// disassembly): a fresh analysis is replacing it.
    resetting: bool,
}
/// Whether `baseline` grew from a seed `seeds` lacks, so it must be rebuilt.
fn outgrown(baseline: &kirin_domain::program::Program, seeds: &Seeds) -> bool {
    baseline
        .seeds
        .iter()
        .any(|(address, isa)| seeds.get(address) != Some(isa))
}
type Seeds = std::collections::BTreeMap<u64, Option<String>>;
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
        let function = undecoded_function(baseline, address)
            .ok_or("No incomplete function at this location")?;
        if !hub
            .analysis
            .get(image)
            .is_some_and(|s| s.analysis.attempted(function))
        {
            return Err("No previous decoding attempt to retry");
        }
        let document =
            crate::knowledge_ui::snapshot(image, cx).ok_or("Annotations are unavailable")?;
        let ranges = document
            .classifications(baseline)
            .map_err(|_| "Manual classifications are unavailable")?;
        automatic_target(baseline, address, &ranges)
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
                hub.expanded
                    .insert(image.clone(), (self.view.clone(), self.notes.clone()));
            });
        }
        let notes = hub.read(cx).expanded[&image].1.clone();
        self.record_decode_notes(notes);
        self.refresh_classification(window, cx);
        let Some(source) = self.source().cloned() else {
            return;
        };
        // Only the active view supplies priority; a pinned view cannot keep
        // replacing the user's navigation hint during unrelated redraws.
        let active = hub
            .read(cx)
            .sources
            .last_active
            .get(&crate::workspaces::id(window))
            .copied();
        let priority = (active == Some(self.id))
            .then(|| {
                self.view
                    .program
                    .function_at(self.view.selected_address())
                    .map(|f| f.start)
            })
            .flatten();
        let document = crate::knowledge_ui::snapshot(&image, cx);
        let ranges = document
            .as_ref()
            .and_then(|d| d.classifications(&self.view.program).ok());
        let baseline = hub.read(cx).expanded[&image].0.program.clone();
        let seeds = document.as_ref().and_then(|d| d.seeds(&baseline).ok());
        let created = document
            .as_ref()
            .and_then(|d| d.created_functions(&baseline).ok())
            .unwrap_or_default();
        let reset = hub.update(cx, |hub, _| {
            let state = hub.analysis.entry(image.clone()).or_default();
            if state.resetting {
                return false;
            }
            if let Some(ranges) = &ranges {
                state.analysis.reconcile_assertions(ranges);
            }
            if state.analysis.is_cancelled() {
                *state = State::default();
            }
            state.source = Some(source.clone());
            if priority.is_some() {
                state.analysis.prioritize(priority);
            }
            let Some(seeds) = &seeds else {
                return false;
            };
            if outgrown(&baseline, seeds) {
                return true;
            }
            state.analysis.reconcile_seeds(baseline.seeds != *seeds);
            state
                .analysis
                .reconcile_unmatched(kirin_application::open::identification_owed(
                    &baseline, &created,
                ));
            false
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
                        // Interactive decompilation/editing has priority over the next batch.
                        if hub
                            .activity
                            .values()
                            .any(|s| s.contains("Decompil") || s.contains("Saving"))
                        {
                            return None;
                        }
                        let baseline = hub.expanded.get(&image)?.0.program.clone();
                        let document = hub.knowledge.get(&image)?.document.clone()?;
                        let ranges = document.classifications(&baseline).ok()?;
                        // A removed seed rebuilds the baseline first.
                        let seeds = document
                            .seeds(&baseline)
                            .ok()
                            .filter(|seeds| !outgrown(&baseline, seeds))?;
                        let created = document.created_functions(&baseline).ok()?;
                        Some((baseline, ranges, seeds, created))
                    })
                    .ok()
                    .flatten();
                let Some((baseline, ranges, seeds, created)) = input else {
                    cx.background_executor()
                        .timer(Duration::from_millis(100))
                        .await;
                    continue;
                };
                let revision = baseline.revision;
                let request = analysis.clone();
                let path = source.clone();
                let worker_ranges = ranges.clone();
                let _ = this.update(cx, |hub, cx| {
                    hub.decoding.insert(image.clone());
                    cx.notify();
                });
                let work = cx.background_executor().spawn(async move {
                    request.run_batch(&path, &baseline, &worker_ranges, &seeds, &created)
                });
                let result = work.await;
                let accepted = this
                    .update(cx, |hub, cx| {
                        if !hub
                            .analysis
                            .get(&image)
                            .is_some_and(|s| s.analysis.same_session(&analysis))
                        {
                            // A batch's snapshot is as large as the
                            // program's, so every one not kept is freed off
                            // the GUI thread: dropped here, they stalled
                            // scrolling for up to a quarter of a second on
                            // dockerd.
                            if let Ok(batch) = result {
                                crate::retire::retire(crate::retire::parts(batch.view), cx);
                            }
                            return false;
                        }
                        hub.decoding.remove(&image);
                        if analysis.is_cancelled() {
                            if let Ok(batch) = result {
                                crate::retire::retire(crate::retire::parts(batch.view), cx);
                            }
                            return false;
                        }
                        match result {
                            Ok(batch) => {
                                let current = hub.expanded.get(&image).map(|e| e.0.program.clone());
                                let current_ranges = current.as_ref().and_then(|p| {
                                    hub.knowledge
                                        .get(&image)?
                                        .document
                                        .as_ref()?
                                        .classifications(p)
                                        .ok()
                                });
                                if current.as_ref().map(|p| p.revision) != Some(revision)
                                    || current_ranges.as_ref() != Some(&ranges)
                                {
                                    analysis.reject(&batch);
                                    crate::retire::retire(crate::retire::parts(batch.view), cx);
                                    cx.notify();
                                    return false;
                                }
                                let entry = hub.expanded.get_mut(&image).unwrap();
                                for note in batch.notes {
                                    if entry.1.len() < 100 && !entry.1.contains(&note) {
                                        entry.1.push(note);
                                    }
                                }
                                // The snapshot replaced, or the batch's own
                                // when nothing changed, is freed off the GUI
                                // thread.
                                let unused = if batch.changed {
                                    std::mem::replace(&mut entry.0, batch.view)
                                } else {
                                    batch.view
                                };
                                crate::retire::retire(crate::retire::parts(unused), cx);
                                cx.notify();
                                batch.changed
                            }
                            Err(error) => {
                                analysis.stop();
                                if let Some(entry) = hub.expanded.get_mut(&image) {
                                    entry.1.push(error);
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
                                kirin_application::decode::background::checkpoint(
                                    &view.program,
                                    path,
                                    notes,
                                )
                            })
                            .await;
                        if let Err(error) = saved {
                            let _ = this.update(cx, |hub, cx| {
                                if let Some(entry) = hub.expanded.get_mut(&image) {
                                    let note =
                                        format!("Analysis checkpoint could not be saved: {error}");
                                    if !entry.1.contains(&note) {
                                        entry.1.push(note);
                                    }
                                }
                                cx.notify();
                            });
                        }
                    }
                    dirty = false;
                    checkpoint = Instant::now();
                }
                // Coalesce publications and give UI/decompiler work a scheduling opportunity.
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

/// Replaces a baseline grown from a seed the project dropped with a fresh
/// analysis, from which the remaining seeds grow again. The new baseline has
/// a later revision, so work on the old one is rejected.
fn rebuild(image: String, source: PathBuf, cx: &mut App) {
    let entity = panel_hub::hub(cx);
    let program = entity.update(cx, |hub, cx| {
        let state = hub.analysis.get_mut(&image)?;
        state.resetting = true;
        state.analysis.cancel();
        // Shown as running analysis meanwhile.
        hub.decoding.insert(image.clone());
        cx.notify();
        Some(hub.expanded.get(&image)?.0.program.clone())
    });
    let Some(program) = program else {
        return;
    };
    let path = source.clone();
    let work = cx.background_executor().spawn(async move {
        kirin_application::open::OpenRequest::default()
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
                    hub.expanded
                        .insert(image.clone(), (prepared.view, prepared.notes));
                    hub.analysis.insert(
                        image,
                        State {
                            source: Some(source),
                            ..State::default()
                        },
                    );
                }
                // Stays resetting: the old baseline remains, without
                // automatic analysis, until the program is reopened.
                Err(error) => {
                    if let Some(entry) = hub.expanded.get_mut(&image) {
                        entry
                            .1
                            .push(format!("Analysis could not be rebuilt: {error}"));
                    }
                }
            }
        });
    })
    .detach();
}

/// Publishes `view` as the baseline of `image`, replacing the one its
/// views show (a program analyzed after it was loaded). Background
/// analysis of the old baseline stops; a new session starts from this one.
pub fn replace_baseline(
    hub: &mut panel_hub::PanelHub,
    image: &str,
    view: kirin_application::program_view::ProgramView,
    notes: Vec<String>,
    source: PathBuf,
    cx: &mut Context<panel_hub::PanelHub>,
) {
    if let Some(state) = hub.analysis.get(image) {
        state.analysis.cancel();
    }
    hub.decoding.remove(image);
    if let Some(old) = hub.expanded.insert(image.to_owned(), (view, notes)) {
        crate::retire::retire(crate::retire::parts(old.0), cx);
    }
    hub.analysis.insert(
        image.to_owned(),
        State {
            source: Some(source),
            ..State::default()
        },
    );
}

pub fn cancel_unused(image: &str, cx: &mut App) {
    let snapshot = panel_hub::hub(cx).update(cx, |hub, _| {
        if hub.contexts.values().any(|c| c.program.image == image) {
            return None;
        }
        let state = hub.analysis.remove(image)?;
        state.analysis.cancel();
        hub.decoding.remove(image);
        hub.classifications.remove(image);
        let (view, notes) = hub.expanded.remove(image)?;
        Some((view, state.source, notes))
    });
    if let Some((view, source, notes)) = snapshot {
        cx.background_executor()
            .spawn(async move {
                if let Some(source) = source {
                    let _ = kirin_application::decode::background::checkpoint(
                        &view.program,
                        source,
                        notes,
                    );
                }
                drop(view);
            })
            .detach();
    }
}

/// Flush accepted snapshots and stop subprocesses during an orderly application exit.
pub fn shutdown(cx: &mut App) -> Task<()> {
    let entity = panel_hub::hub(cx);
    let snapshots = entity.update(cx, |hub, _| {
        for state in hub.analysis.values() {
            state.analysis.cancel();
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
            if let Err(error) =
                kirin_application::decode::background::checkpoint(&program, source, notes)
            {
                log::warn!(target: "kirin::ui", "Could not checkpoint analysis on exit: {error}");
            }
        }
    })
}
