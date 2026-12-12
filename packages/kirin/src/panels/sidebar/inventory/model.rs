//! State of the Inventory panel.
//!
//! It holds the filter, which groups are collapsed, the rows built for the current program,
//! knowledge and filter, and the groups that are opening or closing.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Instant;

use crate::state::App;
use crate::state::reactive::Shared;
use kirin_app::inventory::{Category, Row};
use kirin_app::knowledge::Knowledge;
use kirin_app::navigation::PanelId;
use kirin_core::program::Program;
use zgui::prelude::*;
use zgui::reactive::{Owner, RenderEffect};

use crate::state::retire::retire;

use super::grouped::{GROUPS, Grouped, SYMBOLS};
use crate::panels::sidebar::bound::Bound;

/// Height of Inventory rows and group headers in CSS pixels.
pub const ROW: f32 = 24.;
/// Space between top-level groups.
pub const GAP: f32 = 4.;
/// The time a group takes to open or close.
pub const MOTION: std::time::Duration = std::time::Duration::from_millis(160);

/// The inputs the rows were built from: image, program revision, knowledge revision and filter.
type Key = (String, u64, Option<u64>, String);

/// A rebuild waiting for the worker.
struct Wanted {
    generation: u64,
    program: Arc<Program>,
    knowledge: Option<Arc<Knowledge>>,
    query: String,
}

/// An entry being renamed in place.
#[derive(Clone, Debug, PartialEq)]
pub struct Renaming {
    pub category: Category,
    pub address: u64,
    /// The name it had, which leaving the field unchanged keeps.
    pub original: String,
    /// True while a rename is being saved on a worker. The field is read-only until it finishes.
    pub busy: bool,
    /// Controls whether leaving the field saves, which only happens once it has had focus.
    ///
    /// A closing menu can move focus before the field is shown.
    pub focused: bool,
}

#[derive(Copy, Clone)]
pub struct Inventory {
    pub query: RwSignal<String, LocalStorage>,
    /// Groups that are collapsed when no filter is applied. They are saved with the panel.
    pub collapsed: RwSignal<BTreeSet<Category>, LocalStorage>,
    /// Groups collapsed while filtering, cleared when the filter changes.
    pub filtered_collapsed: RwSignal<BTreeSet<Category>, LocalStorage>,
    pub rows: RwSignal<Shared<Vec<Row>>, LocalStorage>,
    pub grouped: RwSignal<Shared<Grouped>, LocalStorage>,
    /// A rebuild is running or waiting.
    pub loading: RwSignal<bool, LocalStorage>,
    /// Groups opening (`true`) or closing, and when they started.
    pub motion: RwSignal<BTreeMap<Category, (Instant, bool)>, LocalStorage>,
    /// Advanced every frame while a group moves, so the layout follows.
    pub tick: RwSignal<u64, LocalStorage>,
    /// Height in CSS pixels that the groups shared at the last layout.
    pub available: RwSignal<f32, LocalStorage>,
    /// Each top-level group's scroll container, in [`GROUPS`] order.
    pub ports: [NodeRef; 4],
    pub renaming: RwSignal<Option<Renaming>, LocalStorage>,
    /// The name typed while renaming.
    pub draft: RwSignal<String, LocalStorage>,
    key: StoredValue<Option<Key>, LocalStorage>,
    generation: StoredValue<u64, LocalStorage>,
    wanted: StoredValue<Option<Wanted>, LocalStorage>,
    running: StoredValue<bool, LocalStorage>,
    /// The image and filter last published, to scroll back to the top when either changes.
    published: StoredValue<Option<(String, String)>, LocalStorage>,
}

impl Inventory {
    /// Creates the Inventory of panel `id`.
    ///
    /// Its rows are rebuilt when `bound`'s program, its knowledge or the filter changes,
    /// for as long as the current owner lives.
    pub fn new(id: PanelId, bound: Bound) -> Self {
        let app = App::get();
        let this = Self {
            query: RwSignal::new_local(String::new()),
            collapsed: RwSignal::new_local(BTreeSet::new()),
            filtered_collapsed: RwSignal::new_local(BTreeSet::new()),
            rows: RwSignal::new_local(Shared::new(Arc::new(Vec::new()))),
            grouped: RwSignal::new_local(Shared::new(Arc::new(Grouped::default()))),
            loading: RwSignal::new_local(false),
            motion: RwSignal::new_local(BTreeMap::new()),
            tick: RwSignal::new_local(0),
            available: RwSignal::new_local(0.),
            ports: [
                NodeRef::new(),
                NodeRef::new(),
                NodeRef::new(),
                NodeRef::new(),
            ],
            renaming: RwSignal::new_local(None),
            draft: RwSignal::new_local(String::new()),
            key: StoredValue::new_local(None),
            generation: StoredValue::new_local(0),
            wanted: StoredValue::new_local(None),
            running: StoredValue::new_local(false),
            published: StoredValue::new_local(None),
        };
        let owner = Owner::current();
        let effect = RenderEffect::new(move |_| {
            let Some(program) = bound.program.get() else {
                return;
            };
            let knowledge = app.hub.knowledge(&program.image);
            let query = this.query.get();
            let key = (
                program.image.clone(),
                program.revision,
                knowledge.as_ref().map(|k| k.revision()),
                query.clone(),
            );
            if this.key.with_value(|k| k.as_ref() == Some(&key)) {
                return;
            }
            let previous = this.key.with_value(|k| k.as_ref().map(|k| k.3.clone()));
            if previous.as_ref() != Some(&query) {
                this.filtered_collapsed.set(BTreeSet::new());
            }
            this.key.set_value(Some(key));
            let generation = this.generation.with_value(|g| g + 1);
            this.generation.set_value(generation);
            this.loading.set(true);
            app.hub.set_activity(id, Some("Updating Inventory…".into()));
            this.wanted.set_value(Some(Wanted {
                generation,
                program: Arc::clone(&program.0),
                knowledge,
                query,
            }));
            if !this.running.get_value() {
                this.running.set_value(true);
                let run = move || spawn_local(this.drain(id));
                match &owner {
                    Some(owner) => owner.with(run),
                    None => run(),
                };
            }
        });
        on_cleanup_local(move || {
            drop(effect);
            app.hub.set_activity(id, None);
        });
        this
    }

    /// Builds what is wanted on a worker, one rebuild at a time, publishing only the latest.
    async fn drain(self, id: PanelId) {
        let app = App::get();
        while let Some(wanted) = self.wanted.try_update_value(Option::take).flatten() {
            let published = (wanted.program.image.clone(), wanted.query.clone());
            let Wanted {
                generation,
                program,
                knowledge,
                query,
            } = wanted;
            let (rows, grouped) = zgui::reactive::blocking(move || {
                let rows = kirin_app::inventory::rows_with_knowledge(
                    &program,
                    knowledge.as_deref(),
                    &query,
                );
                let grouped = Arc::new(Grouped::new(&rows));
                (Arc::new(rows), grouped)
            })
            .await;
            if self.generation.try_get_value() != Some(generation) {
                // Rejected rows may number hundreds of thousands: freed off the UI thread too.
                retire([rows as _, grouped as _]);
                continue;
            }
            let replaced: [Arc<dyn std::any::Any + Send + Sync>; 2] =
                [self.rows.get_untracked().0, self.grouped.get_untracked().0];
            self.rows.set(Shared::new(rows));
            self.grouped.set(Shared::new(grouped));
            retire(replaced);
            self.loading.set(false);
            app.hub.set_activity(id, None);
            if self
                .published
                .with_value(|p| p.as_ref() != Some(&published))
            {
                for port in self.ports {
                    port.scroll_to(
                        ScrollTarget::Offset(Default::default()),
                        ScrollBehavior::Instant,
                    );
                }
            }
            self.published.set_value(Some(published));
        }
        let _ = self.running.try_set_value(false);
    }

    /// Returns true if a filter is applied.
    pub fn filtering(self) -> bool {
        self.query.with(|q| !q.trim().is_empty())
    }

    /// Returns the set of collapsed groups that applies right now.
    ///
    /// While a filter is applied, the filter has its own set.
    pub fn active_collapsed(self) -> RwSignal<BTreeSet<Category>, LocalStorage> {
        if self.filtering() {
            self.filtered_collapsed
        } else {
            self.collapsed
        }
    }

    /// Returns the same set as `active_collapsed` without tracking, for listeners.
    pub fn active_collapsed_untracked(self) -> RwSignal<BTreeSet<Category>, LocalStorage> {
        if self.query.with_untracked(|q| !q.trim().is_empty()) {
            self.filtered_collapsed
        } else {
            self.collapsed
        }
    }

    /// Opens or closes `category`, animating it.
    pub fn toggle(self, category: Category) {
        let groups = self.active_collapsed_untracked();
        let opening = groups.with_untracked(|g| g.contains(&category));
        groups.update(|g| {
            if opening {
                g.remove(&category);
            } else {
                g.insert(category);
            }
        });
        self.motion.update(|m| {
            m.insert(category, (Instant::now(), opening));
        });
    }

    /// Opens (`open`) or closes every group and subgroup.
    pub fn toggle_all(self, open: bool) {
        for group in GROUPS.iter().chain(SYMBOLS.iter()).map(|(group, _)| *group) {
            if self
                .active_collapsed_untracked()
                .with_untracked(|c| c.contains(&group))
                == open
            {
                self.toggle(group);
            }
        }
    }

    /// Returns whether `category` is collapsed and, while it animates, how far open it is.
    ///
    /// How far open is given from 0 to 1 and changes every frame.
    pub fn state(self, category: Category) -> (bool, Option<f32>) {
        let closed = self.active_collapsed().with(|c| c.contains(&category));
        let openness = self.motion.with(|m| {
            m.get(&category).map(|(start, opening)| {
                self.tick.track();
                let t = start.elapsed().as_secs_f32() / MOTION.as_secs_f32();
                let eased = ease_in_out(t.min(1.));
                if *opening { eased } else { 1. - eased }
            })
        });
        (closed, openness)
    }

    /// Drops motions that have finished, and returns true if any are still running.
    pub fn settle(self) -> bool {
        let finished = self
            .motion
            .with_untracked(|m| m.values().any(|(start, _)| start.elapsed() >= MOTION));
        if finished {
            self.motion
                .update(|m| m.retain(|_, (start, _)| start.elapsed() < MOTION));
        }
        self.motion.with_untracked(|m| !m.is_empty())
    }

    /// Scrolls Symbols' list so `category`'s header is at its top.
    pub fn reveal_subgroup(self, category: Category) {
        let collapsed = self.active_collapsed_untracked().get_untracked();
        let grouped = self.grouped.get_untracked();
        let mut position = None;
        let mut rows = 0;
        for &(child, _) in &SYMBOLS {
            if child == category {
                position = Some(rows);
            }
            rows += 1;
            if !collapsed.contains(&child) {
                rows += grouped.entries(child).len();
            }
        }
        let Some(position) = position else {
            return;
        };
        // Where the header sits once the list has its new length: a list too long for its
        // container maps its scroll range onto the rows.
        let port = self.ports[0];
        let scale = port.scale();
        let scale = if scale > 0. { scale } else { 1. };
        let height = port.scroll_position().scrollport.height.0 / scale;
        let offset = zgui_ui::virtualize::window(rows, ROW, height, 0., 0).offset_of(position);
        let y = offset * scale;
        self.ports[0].scroll_to(
            ScrollTarget::Offset(zgui::geom::Point::new(
                zgui::geom::DevicePx(0.),
                zgui::geom::DevicePx(y),
            )),
            ScrollBehavior::Instant,
        );
    }
}

/// Returns the quadratic ease in and out of `t`.
fn ease_in_out(t: f32) -> f32 {
    if t < 0.5 {
        2. * t * t
    } else {
        let x = -2. * t + 2.;
        1. - x * x / 2.
    }
}
