//! Memory map of the address space of the selected region.
//!
//! The map paints the address space in at most 512 bins, which `kirin_app::memory::overview`
//! computes. Hit testing uses the real spans of the regions, so a click in a gap selects nothing.
//! Gaps are left blank.

use std::sync::Arc;

use kirin_app::memory::layout::{Backing, Block};
use kirin_app::memory::overview::Space;
use zgui::prelude::*;

use super::model::RegionEditor;
use crate::widgets::controls::TipProps;

/// Returns the color class that paints `block`.
///
/// A block without bytes is `unavailable`. Otherwise, the class is the strongest permission of the
/// block, or `none` when it has no permission.
pub fn kind(block: &Block) -> &'static str {
    if matches!(block.backing, Backing::Unavailable) {
        "unavailable"
    } else if block.executable {
        "execute"
    } else if block.writable {
        "write"
    } else if block.readable {
        "read"
    } else {
        "none"
    }
}

/// Run of adjacent bins that paint the same region.
///
/// `from` is the first bin of the run, and `to` is the bin after its last.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Run {
    from: usize,
    to: usize,
    region: usize,
    kind: &'static str,
}

/// Returns the runs of `space` that paint a region. Gaps produce no run.
fn runs(space: &Space, blocks: &[Block]) -> Vec<Run> {
    let mut runs = Vec::new();
    let mut i = 0;
    while i < space.bins.len() {
        let from = i;
        let id = space.bins[i];
        while i < space.bins.len() && space.bins[i] == id {
            i += 1;
        }
        if let Some(region) = id
            && let Some(block) = blocks.get(region)
        {
            runs.push(Run {
                from,
                to: i,
                region,
                kind: kind(block),
            });
        }
    }
    runs
}

/// Returns the entries of the legend, each with its label and color class.
fn legend() -> Vec<(String, &'static str)> {
    vec![
        (tr!("region-legend-executable"), "execute"),
        (tr!("region-legend-writable"), "write"),
        (tr!("region-legend-read-only"), "read"),
        (tr!("region-legend-unavailable"), "unavailable"),
    ]
}

fn percent(share: f64) -> Option<String> {
    Some(format!("{:.4}%", share * 100.0))
}

/// Shows the memory map of the address space of the selected region with a legend.
///
/// Pressing the primary button on a region selects it.
#[component]
pub fn MemoryMap(editor: RegionEditor) -> impl IntoView {
    let bar = NodeRef::new();
    let space_name = Memo::new(move |_| {
        let selected = editor.selected.get();
        editor.layout.with(|l| {
            selected
                .and_then(|i| l.blocks.get(i))
                .map_or_else(|| editor.primary(), |b| b.space.clone())
        })
    });
    let space = move || -> Option<Arc<Space>> {
        let name = space_name.get();
        editor.overview.with(|o| o.spaces.get(&name).cloned())
    };
    let bins = move || space().map_or(1, |s| s.bins.len().max(1)) as f64;
    let all_runs = move || {
        let Some(space) = space() else {
            return Vec::new();
        };
        editor.layout.with(|l| runs(&space, &l.blocks))
    };
    let selection = move || {
        let space = space()?;
        let name = space_name.get();
        let index = editor.selected.get()?;
        editor.layout.with(|l| {
            let b = l.blocks.get(index).filter(|b| b.space == name)?;
            Some((
                space.fraction(b.start) as f64,
                space.fraction(b.end().unwrap_or(b.start)) as f64,
            ))
        })
    };
    let detail = move || {
        let name = space_name.get();
        let index = editor.hover.get().or(editor.selected.get());
        let labels = editor.overview.with(|o| Arc::clone(&o.labels));
        index
            .and_then(|i| {
                editor.layout.with(|l| {
                    let b = l.blocks.get(i).filter(|b| b.space == name)?;
                    Some(format!(
                        "{}  0x{:x}–0x{:x}",
                        labels.get(i).cloned().unwrap_or_default(),
                        b.start,
                        b.end().unwrap_or(b.start)
                    ))
                })
            })
            .unwrap_or_else(|| tr!("region-map-hover"))
    };
    let range = move || {
        space()
            .map(|s| format!("0x{:x}–0x{:x}", s.start, s.end))
            .unwrap_or_default()
    };
    let hit = move |x: f32| -> Option<usize> {
        let name = space_name.get_untracked();
        let space = editor
            .overview
            .with_untracked(|o| o.spaces.get(&name).cloned())?;
        let bounds = bar.window_bounds()?;
        let scale = bar.scale().max(0.1);
        let left = bounds.origin.x.0 / scale;
        let width = (bounds.size.width.0 / scale).max(1.0);
        space.hit(f64::from(x - left) / f64::from(width))
    };
    let tip = Signal::derive_local(move || {
        if editor.busy.get() || editor.editing() {
            tr!("region-map-finish-editing")
        } else {
            tr!("region-map-click")
        }
    });
    view! {
        column(class = "ki-map") {
            row(class = "ki-map__head") {
                text(class = "ki-map__space kirin-ellipsis") {{move || tr!("region-address-space", space = space_name.get())}}
                for entry in move || legend(), key = |entry: &(String, &'static str)| entry.1 {
                    row(class = "ki-map__legend") {
                        box(class = "ki-map__swatch", attr:data-kind = entry.1) {}
                        text {{entry.0}}
                    }
                }
            }
            Tip(text = tip) {
                stack(
                    class = "ki-map__bar",
                    node_ref = bar,
                    a11y:role = {Role::Group},
                    a11y:label = tr!("region-memory-map"),
                    on:pointer_move = move |ev| {
                        let found = hit(ev.position.x.0);
                        if editor.hover.get_untracked() != found {
                            editor.hover.set(found);
                        }
                    },
                    on:pointer_leave = move |_| {
                        if editor.hover.get_untracked().is_some() {
                            editor.hover.set(None);
                        }
                    },
                    on:pointer_down = move |ev| {
                        if ev.button != Some(PointerButton::Primary) {
                            return;
                        }
                        if let Some(index) = hit(ev.position.x.0) {
                            editor.select(index);
                        }
                    }
                ) {
                    for run in move || all_runs(), key = |run: &Run| run.clone() {
                        box(
                            class = "ki-map__run",
                            class:ki-map-run-after = run.from > 0,
                            attr:data-kind = run.kind,
                            style:left = move || percent(run.from as f64 / bins()),
                            style:width = move || percent((run.to - run.from) as f64 / bins())
                        ) {}
                    }
                    box(
                        class = "ki-map__selection",
                        attr:data-on = move || selection().map(|_| "true".to_owned()),
                        style:left = move || selection().and_then(|(start, _)| percent(start)),
                        style:width = move || selection().and_then(|(start, end)| percent((end - start).max(0.0)))
                    ) {}
                }
            }
            row(class = "ki-map__foot") {
                text(class = "ki-map__detail kirin-ellipsis") {{detail}}
                text(class = "kirin-mono") {{range}}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kirin_app::memory::layout::Layout;
    use kirin_app::memory::overview::Overview;

    fn block(start: u64, length: u64, executable: bool) -> Block {
        Block {
            name: format!("r{start:x}"),
            space: "ram".into(),
            start,
            length,
            readable: true,
            writable: false,
            executable,
            backing: Backing::Zero,
        }
    }

    #[test]
    fn runs_join_bins_and_leave_gaps_blank() {
        let layout = Layout {
            version: 1,
            blocks: vec![block(0, 0x100, true), block(0x300, 0x100, false)],
        };
        let overview = Overview::new(&layout);
        let space = &overview.spaces["ram"];
        let runs = runs(space, &layout.blocks);
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].kind, "execute");
        assert_eq!(runs[1].kind, "read");
        assert!(runs[0].to <= runs[1].from);
        assert!(runs.len() <= 512);
    }

    #[test]
    fn the_top_of_the_address_space_maps_exactly() {
        let layout = Layout {
            version: 1,
            blocks: vec![
                block(0, 0x1000, true),
                block(u64::MAX - 0x1fff, 0x1000, false),
            ],
        };
        let overview = Overview::new(&layout);
        let space = &overview.spaces["ram"];
        assert_eq!(space.hit(0.0), Some(0));
        assert_eq!(space.bins[space.bins.len() - 1], Some(1));
        assert_eq!(runs(space, &layout.blocks).len(), 2);
    }
}
