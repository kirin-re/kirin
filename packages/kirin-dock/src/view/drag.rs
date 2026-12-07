//! Dragging a tab.
//!
//! Along its own tab bar, a dragged tab reorders. Over another group, it joins that group's tabs or
//! splits the group, and over an edge of the dock it goes along that whole edge. A tab dragged out
//! of the window is handed to the host. Escape cancels the drag.

use zgui::prelude::*;

use crate::PanelId;
use crate::model::geometry::{STRIP, edge_rect};
use crate::model::place::Edge;
use crate::model::state::Landing;
use crate::model::targets::{Px, edge_at, slot_at, zone_at};
use crate::model::tree::{NodeId, Zone};
use crate::view::area::{Area, Refs};

/// Distance in CSS pixels that the pointer travels before a press on a tab becomes a drag.
pub(crate) const DRAG_START: f32 = 5.0;
/// How far in CSS pixels a tab can stray above or below its tab bar and still count as reordering.
const STRIP_SLACK: f32 = 12.0;

#[derive(Copy, Clone, PartialEq, Debug)]
pub(crate) enum Phase {
    /// Move the tab within its tab bar to position `index` among the other tabs.
    Reorder { index: usize },
    /// Over the dock, where a release lands it (nowhere when `None`).
    Over(Option<Landing>),
    /// Outside the window: a release hands it to the host.
    Outside,
    /// Escape was pressed. The pointer is still down, and its release does nothing.
    Cancelled,
}

/// A tab being dragged, with its panel, the group it came from and the pointer position.
///
/// The pointer is in window CSS pixels. The drag also records what a release would do, and where
/// the drop preview shows it, in the field's pixels.
#[derive(Copy, Clone, PartialEq, Debug)]
pub(crate) struct Drag {
    pub panel: PanelId,
    pub from: NodeId,
    pub x: f32,
    pub y: f32,
    pub phase: Phase,
    pub preview: Option<Px>,
}

impl Drag {
    /// Returns the slot in the tab bar of group `id` where the insertion marker goes.
    ///
    /// The slot counts the group's tabs without the one being dragged.
    pub fn slot_in(&self, id: NodeId) -> Option<usize> {
        match self.phase {
            Phase::Reorder { index } if self.from == id => Some(index),
            Phase::Over(Some(Landing::Into {
                group,
                index: Some(index),
            })) if group == id => Some(index),
            _ => None,
        }
    }
}

impl Area {
    pub fn begin_drag(self, panel: PanelId, from: NodeId, x: f32, y: f32) {
        self.drag.set(Some(Drag {
            panel,
            from,
            x,
            y,
            phase: Phase::Reorder { index: 0 },
            preview: None,
        }));
        self.drag_to(x, y);
    }

    pub fn drag_to(self, x: f32, y: f32) {
        let Some(mut drag) = self.drag.get_untracked() else {
            return;
        };
        if drag.phase == Phase::Cancelled {
            return;
        }
        (drag.x, drag.y) = (x, y);
        (drag.phase, drag.preview) = self.aim(&drag);
        if self.drag.get_untracked() != Some(drag) {
            self.drag.set(Some(drag));
        }
    }

    /// Carries out whatever the drag was over when the pointer came up.
    pub fn end_drag(self) {
        let Some(drag) = self.drag.get_untracked() else {
            return;
        };
        self.drag.set(None);
        match drag.phase {
            Phase::Reorder { index } => self.dock.reorder(drag.panel, index),
            Phase::Over(Some(landing)) => self.dock.land(drag.panel, landing),
            Phase::Outside => {
                if let Some(host) = self.dock.host() {
                    (host.dropped_outside)(drag.panel, (drag.x, drag.y));
                }
            }
            Phase::Over(None) | Phase::Cancelled => {}
        }
    }

    /// Cancels the drag on Escape, so it shows nothing and its release does nothing.
    ///
    /// Returns true if there was a drag to cancel.
    pub fn cancel_drag(self) -> bool {
        let live = self
            .drag
            .with_untracked(|d| d.is_some_and(|d| d.phase != Phase::Cancelled));
        if live {
            self.drag.update(|d| {
                if let Some(d) = d {
                    d.phase = Phase::Cancelled;
                    d.preview = None;
                }
            });
        }
        live
    }

    /// Returns what a release at the drag's position would do, and its preview.
    ///
    /// The preview is in field pixels.
    fn aim(self, drag: &Drag) -> (Phase, Option<Px>) {
        let (x, y) = (drag.x, drag.y);
        let outside = self.window.is_some_and(|size| {
            let (w, h) = size.get_untracked();
            x < 0.0 || y < 0.0 || x >= w || y >= h
        });
        if outside {
            return (Phase::Outside, None);
        }
        let Some(field) = self.field_px() else {
            return (Phase::Over(None), None);
        };
        let local = |r: Px| r.relative_to((field.x, field.y));
        let groups = self.dock.arranged.with_untracked(|a| {
            a.groups
                .iter()
                .map(|g| (g.id, g.tabs.clone()))
                .collect::<Vec<_>>()
        });

        // Along its own tab bar.
        if let Some(strip) = self.measure(&drag.from, |r: &Refs| &r.strips)
            && strip.grow(STRIP_SLACK).contains(x, y)
            && strip.x <= x
            && x < strip.x + strip.w
        {
            let tabs = groups
                .iter()
                .find(|(id, _)| *id == drag.from)
                .map(|(_, tabs)| tabs.clone())
                .unwrap_or_default();
            return (
                Phase::Reorder {
                    index: self.slot(&tabs, drag.panel, x),
                },
                None,
            );
        }

        // Another group's tab bar: among its tabs.
        for (id, tabs) in &groups {
            if *id == drag.from {
                continue;
            }
            if let Some(strip) = self.measure(id, |r: &Refs| &r.strips)
                && strip.contains(x, y)
            {
                let landing = Landing::Into {
                    group: *id,
                    index: Some(self.slot(tabs, drag.panel, x)),
                };
                let card = self.measure(id, |r: &Refs| &r.frames).map(local);
                return (Phase::Over(Some(landing)), card);
            }
        }

        // An edge of the whole dock, while it has panels to go beside.
        if let Some(edge) = edge_at(field, x, y)
            && self.dock.state.with_untracked(|s| s.root.is_some())
        {
            let preview = edge_rect((f64::from(field.w), f64::from(field.h)), edge);
            let rect = Px {
                x: preview.x as f32,
                y: preview.y as f32,
                w: preview.w as f32,
                h: preview.h as f32,
            };
            return (Phase::Over(Some(Landing::Edge(edge))), Some(rect));
        }

        // A group's content: beside it, or in its tabs.
        for (id, tabs) in &groups {
            let Some(card) = self.measure(id, |r: &Refs| &r.frames) else {
                continue;
            };
            if !card.contains(x, y) {
                continue;
            }
            let body = Px {
                y: card.y + STRIP as f32,
                h: (card.h - STRIP as f32).max(1.0),
                ..card
            };
            let zone = zone_at(body, x, y);
            let own = *id == drag.from;
            if own && (zone == Zone::Center || tabs.len() < 2) {
                return (Phase::Over(None), None);
            }
            let (landing, preview) = match zone {
                Zone::Center => (
                    Landing::Into {
                        group: *id,
                        index: None,
                    },
                    card,
                ),
                zone => (Landing::Beside { group: *id, zone }, body.part(zone)),
            };
            return (Phase::Over(Some(landing)), Some(local(preview)));
        }

        // An empty dock.
        if self.dock.state.with_untracked(|s| s.root.is_none())
            && let Some(empty) = crate::view::area::px_of(self.empty)
            && empty.contains(x, y)
        {
            return (Phase::Over(Some(Landing::Empty)), Some(local(empty)));
        }
        (Phase::Over(None), None)
    }

    /// Returns where a tab of another dock released at `(x, y)` lands in this dock, if anywhere.
    pub fn aim_foreign(self, panel: PanelId, x: f32, y: f32) -> Option<Landing> {
        let drag = Drag {
            panel,
            // No group of this dock: every group is another one.
            from: NodeId::MAX,
            x,
            y,
            phase: Phase::Over(None),
            preview: None,
        };
        match self.aim(&drag).0 {
            Phase::Over(landing) => landing,
            _ => None,
        }
    }

    /// Returns the slot among `tabs`, without `panel`, where a tab dropped at `x` goes.
    fn slot(self, tabs: &[PanelId], panel: PanelId, x: f32) -> usize {
        let spans: Vec<(f32, f32)> = tabs
            .iter()
            .filter(|p| **p != panel)
            .filter_map(|p| self.measure(p, |r: &Refs| &r.tabs))
            .map(|r| (r.x, r.w))
            .collect();
        slot_at(&spans, x)
    }

    /// Returns the position of the insertion marker in the tab bar of group `id`, in pixels from
    /// the bar's left edge.
    pub fn marker_x(self, id: NodeId, drag: &Drag) -> Option<f32> {
        let index = drag.slot_in(id)?;
        let strip = self.measure(&id, |r: &Refs| &r.strips)?;
        let tabs: Vec<Px> = self
            .dock
            .arranged
            .with_untracked(|a| a.group(id).map(|g| g.tabs.clone()))?
            .into_iter()
            .filter(|p| *p != drag.panel)
            .filter_map(|p| self.measure(&p, |r: &Refs| &r.tabs))
            .collect();
        let x = match tabs.get(index) {
            Some(tab) => tab.x,
            None => tabs.last().map_or(strip.x, |t| t.x + t.w),
        };
        Some(x - strip.x)
    }

    /// Returns what releasing the drag would do, in words.
    pub fn hint(self, drag: &Drag) -> String {
        let title = |id: NodeId| {
            let panel = self
                .dock
                .state
                .with_untracked(|s| s.group(id).map(|g| g.active));
            match (panel, self.dock.host()) {
                (Some(panel), Some(host)) => (host.title)(panel),
                _ => "the group".to_owned(),
            }
        };
        match drag.phase {
            Phase::Over(None) => "Release to cancel · Esc".to_owned(),
            Phase::Over(Some(Landing::Into { group, .. })) => {
                format!("Add to the tabs of {}", title(group))
            }
            Phase::Over(Some(Landing::Beside { group, zone })) => {
                let side = match zone {
                    Zone::Left => "left of",
                    Zone::Right => "right of",
                    Zone::Top => "above",
                    _ => "below",
                };
                format!("Split {side} {}", title(group))
            }
            Phase::Over(Some(Landing::Edge(edge))) => {
                let side = match edge {
                    Edge::Left => "left",
                    Edge::Right => "right",
                    Edge::Top => "top",
                    Edge::Bottom => "bottom",
                };
                format!("Place along the {side} edge")
            }
            Phase::Over(Some(Landing::Empty)) => "Open here".to_owned(),
            Phase::Outside => "Release to detach".to_owned(),
            Phase::Reorder { .. } | Phase::Cancelled => String::new(),
        }
    }
}
