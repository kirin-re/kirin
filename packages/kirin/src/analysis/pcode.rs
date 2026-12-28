//! Lazy on-demand raw P-code lifting per image, driven by open program views.
//!
//! Nothing runs for an image until at least one view selects `Representation::Pcode`. Once
//! requested, the worker lifts the cursor and visible viewport instruction ranges via the resident
//! decode server and caches raw `PcodeOp`s on `Hub::pcode`.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

use kirin_app::pcode::{Pcode, lift_ranges};
use kirin_core::program::Program;
use zgui::prelude::*;

use crate::state::App;
use crate::state::tasks;

thread_local! {
    static RUNNING: RefCell<BTreeSet<String>> = const { RefCell::new(BTreeSet::new()) };
}

/// Starts the reactive driver that launches per-image P-code lifting loops on demand.
pub fn start() {
    let driver = zgui::reactive::RenderEffect::new(move |_| {
        let app = App::get();
        let wanted = app.hub.pcode_wanted.get();
        let images: BTreeSet<String> = wanted.values().map(|d| d.image.clone()).collect();
        for program_id in images {
            let start_loop = RUNNING.with(|set| set.borrow_mut().insert(program_id.clone()));
            if start_loop {
                spawn_local(lift_loop(program_id));
            }
        }
    });
    StoredValue::new_local(driver);
}

fn current_demand(program_id: &str) -> Option<(Option<PathBuf>, Vec<Range<u64>>)> {
    let hub = App::get().hub;
    hub.pcode_wanted.with_untracked(|wanted| {
        let mut found = false;
        let mut source = None;
        let mut ranges = Vec::new();
        for demand in wanted.values() {
            if demand.image != program_id {
                continue;
            }
            found = true;
            if source.is_none() {
                source = demand.source.clone();
            }
            for range in &demand.ranges {
                if !ranges.contains(range) {
                    ranges.push(range.clone());
                }
            }
        }
        found.then_some((source, ranges))
    })
}

fn current_program(program_id: &str) -> Option<Arc<Program>> {
    let hub = App::get().hub;
    hub.contexts
        .with_untracked(|contexts| {
            contexts
                .values()
                .find(|c| c.program.id == program_id)
                .map(|c| c.program.clone())
        })
        .or_else(|| {
            hub.baselines.with_untracked(|baselines| {
                baselines.get(program_id).map(|b| b.view.program.clone())
            })
        })
}

fn set_error(program_id: &str, error: Option<String>) {
    let hub = App::get().hub;
    let _ = hub.pcode_error.try_update(|map| match error {
        Some(message) => {
            map.insert(program_id.to_owned(), message);
        }
        None => {
            map.remove(program_id);
        }
    });
}

fn set_decoding(program_id: &str, active: bool) {
    let hub = App::get().hub;
    let _ = hub.pcode_decoding.try_update(|set| {
        if active {
            set.insert(program_id.to_owned());
        } else {
            set.remove(program_id);
        }
    });
}

/// Returns `true` if `range` contains at least one decoded instruction not yet in `existing`.
fn range_needs_lifting(program: &Program, range: &Range<u64>, existing: Option<&Pcode>) -> bool {
    let first = program
        .instructions
        .partition_point(|i| i.address < range.start);
    program.instructions[first..]
        .iter()
        .take_while(|i| i.address < range.end)
        .any(|i| existing.is_none_or(|pcode| !pcode.contains(i.address)))
}

async fn lift_loop(program_id: String) {
    let mut attempted_rev = u64::MAX;
    let mut retry_gen = 0u64;
    let mut attempted: BTreeSet<(u64, u64)> = BTreeSet::new();

    while let Some((source, ranges)) = current_demand(&program_id) {
        let hub = App::get().hub;
        if !hub.decompiler_busy.with_untracked(|b| b.is_empty()) {
            set_decoding(&program_id, false);
            tasks::until(move || hub.decompiler_busy.with(|b| b.is_empty())).await;
            continue;
        }

        let Some(source) = source else {
            set_decoding(&program_id, false);
            let img = program_id.clone();
            tasks::until(move || {
                hub.pcode_wanted.with(|w| {
                    w.values().any(|d| d.image == img && d.source.is_some())
                        || !w.values().any(|d| d.image == img)
                })
            })
            .await;
            continue;
        };

        let Some(program) = current_program(&program_id) else {
            set_decoding(&program_id, false);
            break;
        };

        let revision = program.revision;
        let current_retry = hub
            .pcode_retry
            .with_untracked(|map| map.get(&program_id).copied().unwrap_or(0));
        if attempted_rev != revision || retry_gen != current_retry {
            attempted_rev = revision;
            retry_gen = current_retry;
            attempted.clear();
        }
        let _ = hub.pcode.try_update(|map| {
            let entry = map
                .entry(program_id.clone())
                .or_insert_with(|| (revision, Arc::default()));
            if entry.0 != revision {
                *entry = (revision, Arc::default());
            }
        });

        let pending: Vec<Range<u64>> = hub.pcode.with_untracked(|map| {
            let existing = map.get(&program_id).map(|(_, p)| p.as_ref());
            ranges
                .iter()
                .filter(|r| {
                    r.end > r.start
                        && !attempted.contains(&(r.start, r.end))
                        && range_needs_lifting(&program, r, existing)
                })
                .cloned()
                .collect()
        });

        if pending.is_empty() {
            set_decoding(&program_id, false);
            let img = program_id.clone();
            let prev_ranges = ranges;
            tasks::until(move || {
                let Some(next_ranges) = hub.pcode_wanted.with(|w| {
                    let mut found = false;
                    let mut out = Vec::new();
                    for d in w.values() {
                        if d.image != img {
                            continue;
                        }
                        found = true;
                        for r in &d.ranges {
                            if !out.contains(r) {
                                out.push(r.clone());
                            }
                        }
                    }
                    found.then_some(out)
                }) else {
                    return true;
                };
                if next_ranges != prev_ranges {
                    return true;
                }
                let latest_rev = hub
                    .contexts
                    .with(|c| {
                        c.values()
                            .find(|c| c.program.id == img)
                            .map(|c| c.program.revision)
                    })
                    .or_else(|| {
                        hub.baselines
                            .with(|b| b.get(&img).map(|b| b.view.program.revision))
                    });
                let latest_retry = hub
                    .pcode_retry
                    .with(|map| map.get(&img).copied().unwrap_or(0));
                latest_rev != Some(revision) || latest_retry != retry_gen
            })
            .await;
            continue;
        }

        for range in &pending {
            attempted.insert((range.start, range.end));
        }

        set_decoding(&program_id, true);
        let program_arc = program.clone();
        let result = blocking(move || lift_ranges(&source, &program_arc, &pending)).await;

        match result {
            Ok(lifted) => {
                set_error(&program_id, None);
                if !lifted.is_empty() {
                    let _ = hub.pcode.try_update(|map| {
                        let entry = map
                            .entry(program_id.clone())
                            .or_insert_with(|| (revision, Arc::default()));
                        if entry.0 != revision {
                            *entry = (revision, Arc::default());
                        }
                        Arc::make_mut(&mut entry.1).merge(lifted);
                    });
                }
            }
            Err(error) => {
                log::warn!(target: "kirin::analysis", "Could not lift P-code for {program_id}: {error}");
                set_error(&program_id, Some(error.to_string()));
            }
        }
    }

    set_decoding(&program_id, false);
    set_error(&program_id, None);
    RUNNING.with(|set| {
        set.borrow_mut().remove(&program_id);
    });
}
