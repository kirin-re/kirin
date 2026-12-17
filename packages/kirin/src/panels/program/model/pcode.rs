//! Synchronizes a program view's P-code demand and `Listing` row counts with `Hub`.

use std::ops::Range;
use std::sync::Arc;

use kirin_app::pcode::Representation;
use kirin_core::program::Program;
use zgui::prelude::*;
use zgui::reactive::RenderEffect;

use super::ProgramModel;
use crate::state::App;
use crate::state::hub::PcodeDemand;

/// Maximum standalone instructions lifted on each side of a visible instruction outside a function.
const STANDALONE_RADIUS: usize = 64;

/// Delay before publishing viewport-driven P-code demand while scrolling or scrubbing the minimap.
const SCROLL_DEBOUNCE: std::time::Duration = std::time::Duration::from_millis(35);

/// Appends the lifting range(s) covering `address` to `ranges`.
///
/// Inside a function, all non-empty blocks of that function are queued together so Graph view and
/// linear scrolling receive the complete function. Outside any function, the contiguous run of
/// decoded instructions around `address` is queued in bounded chunks.
fn push_ranges_for(program: &Program, address: u64, ranges: &mut Vec<Range<u64>>) {
    if let Some(func) = program.function_at(address) {
        for block in &func.blocks {
            if block.end > block.start {
                let range = block.start..block.end;
                if !ranges.contains(&range) {
                    ranges.push(range);
                }
            }
        }
        return;
    }

    let Ok(center) = program
        .instructions
        .binary_search_by_key(&address, |i| i.address)
    else {
        return;
    };

    let mut first = center;
    let min_first = center.saturating_sub(STANDALONE_RADIUS);
    while first > min_first {
        let prev = &program.instructions[first - 1];
        let curr = &program.instructions[first];
        let contiguous = prev.address + prev.bytes.len() as u64 == curr.address;
        if !contiguous || program.function_at(prev.address).is_some() {
            break;
        }
        first -= 1;
    }

    let mut last = center;
    let max_last = (center + STANDALONE_RADIUS).min(program.instructions.len() - 1);
    while last < max_last {
        let curr = &program.instructions[last];
        let next = &program.instructions[last + 1];
        let contiguous = curr.address + curr.bytes.len() as u64 == next.address;
        if !contiguous || program.function_at(next.address).is_some() {
            break;
        }
        last += 1;
    }

    let start = program.instructions[first].address;
    let end_instr = &program.instructions[last];
    let end = end_instr.address + end_instr.bytes.len() as u64;
    if end > start {
        let range = start..end;
        if !ranges.contains(&range) {
            ranges.push(range);
        }
    }
}

/// Collects and publishes P-code demand for `model`'s current cursor and visible viewport.
fn publish_demand(model: ProgramModel, hub: crate::state::hub::Hub) {
    if model.representation.get_untracked() != Representation::Pcode {
        let _ = hub.pcode_wanted.try_update(|w| {
            w.remove(&model.id);
        });
        return;
    }
    let program = model.program_untracked();
    let cursor = model.cursor.get_untracked();
    let source = model.source.get_untracked();
    let window = model.viewport_untracked().window();

    let mut ranges = Vec::new();
    push_ranges_for(&program, cursor, &mut ranges);
    model.listing.with_untracked(|listing| {
        let len = listing.0.len();
        if len == 0 {
            return;
        }
        let first = window.start.min(len - 1);
        let last = window.end.saturating_sub(1).min(len - 1);
        for row_index in (first..=last).step_by(4).chain(std::iter::once(last)) {
            if let Some(row) = listing.0.row(row_index) {
                push_ranges_for(&program, row.address(), &mut ranges);
            }
        }
    });

    let demand = PcodeDemand {
        image: program.image.clone(),
        source,
        ranges,
    };
    let _ = hub.pcode_wanted.try_update(|w| {
        if w.get(&model.id) != Some(&demand) {
            w.insert(model.id, demand);
        }
    });
}

/// Publishes P-code demand for `model` and updates its `Listing` row counts from `hub.pcode`.
pub fn start(model: ProgramModel) {
    let hub = App::get().hub;
    let id = model.id;
    let debounce = StoredValue::new_local(None);
    let last_target = StoredValue::new_local(None::<(String, u64)>);

    let demand = RenderEffect::new(move |_| {
        if model.representation.get() != Representation::Pcode {
            debounce.set_value(None);
            last_target.set_value(None);
            let _ = hub.pcode_wanted.try_update(|w| {
                w.remove(&id);
            });
            return;
        }
        let program = model.program.get();
        let _cursor = model.cursor.get();
        let _source = model.source.get();
        let _window = model.viewport().window();

        let target = (program.image.clone(), program.revision);
        let immediate = last_target.with_value(|prev| prev.as_ref() != Some(&target));
        last_target.set_value(Some(target));

        if immediate {
            debounce.set_value(None);
            publish_demand(model, hub);
            return;
        }

        if let Some(timers) = model.timers.get_value() {
            let handle = timers.set_timeout(SCROLL_DEBOUNCE, move || {
                publish_demand(model, hub);
            });
            debounce.set_value(Some(handle));
        } else {
            publish_demand(model, hub);
        }
    });

    let sync_listing = RenderEffect::new(move |_| {
        let rep = model.representation.get();
        let program = model.program.get();
        let pcode = if rep == Representation::Pcode {
            hub.pcode_for(&program.image, program.revision)
        } else {
            None
        };
        let mut next = model.view.with_untracked(|v| (*v.listing).clone());
        if next.set_pcode(pcode.as_deref()) {
            let top_address = model.view.with_untracked(|v| {
                let row = model
                    .viewport_untracked()
                    .top
                    .row()
                    .min(v.listing.len().saturating_sub(1));
                v.listing.row(row).map(|r| r.address())
            });
            let next = Arc::new(next);
            let _ = model.view.try_update(|view| {
                view.listing = next;
            });
            if let Some(addr) = top_address
                && let Some(new_row) = model.view.with_untracked(|v| v.listing.row_for_address(addr))
            {
                model.scroll_to(
                    model
                        .viewport_untracked()
                        .clamp(kirin_app::program_view::linear::scroll::Position::at(
                            new_row,
                        )),
                );
            }
        }
    });

    on_cleanup_local(move || {
        debounce.set_value(None);
        drop((demand, sync_listing));
        let _ = hub.pcode_wanted.try_update(|w| {
            w.remove(&id);
        });
    });
}
