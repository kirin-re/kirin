//! Inventory panel model.
//!
//! The Inventory panel keeps its state in a model.
//!
//! The state consists of the filter, the collapsed groups, and any groups that are opening or
//! closing. It also includes the rows built for the current program and knowledge. A worker
//! rebuilds the rows when the program, the knowledge, or the filter changes.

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
/// Duration of the animation that opens or closes a group.
pub const MOTION: std::time::Duration = std::time::Duration::from_millis(160);

/// Inputs of a row build: the image and revision of the program, the knowledge revision, and the
/// filter text.
type Key = (String, u64, Option<u64>, String);

/// Rebuild that waits for the worker.
struct Wanted {
    generation: u64,
    program: Arc<Program>,
    knowledge: Option<Arc<Knowledge>>,
    query: String,
}

/// Entry being renamed in place.
#[derive(Clone, Debug, PartialEq)]
pub struct Renaming {
    pub category: Category,
    pub address: u64,
    /// Name of the entry before the rename. Leaving the field with this name saves nothing.
    pub original: String,
    /// If true, the rename is being saved. The field is read-only until the save finishes.
    pub busy: bool,
    /// If true, leaving the field saves the typed name.
    ///
    /// The field must have had focus first, because a closing menu can move focus before the field
    /// is shown.
    pub focused: bool,
}

/// Model of an Inventory panel. Its view and its rebuild worker use it.
#[derive(Copy, Clone)]
pub struct Inventory {
    pub query: RwSignal<String, LocalStorage>,
    /// Groups that are collapsed when no filter is applied. They are saved with the panel.
    pub collapsed: RwSignal<BTreeSet<Category>, LocalStorage>,
    /// Groups collapsed while filtering. They are cleared when the filter changes.
    pub filtered_collapsed: RwSignal<BTreeSet<Category>, LocalStorage>,
    pub rows: RwSignal<Shared<Vec<Row>>, LocalStorage>,
    pub grouped: RwSignal<Shared<Grouped>, LocalStorage>,
    /// If true, a rebuild is running or waiting.
    pub loading: RwSignal<bool, LocalStorage>,
    /// Groups that are opening or closing, with the start time of each and whether it opens.
    pub motion: RwSignal<BTreeMap<Category, (Instant, bool)>, LocalStorage>,
    /// Counter advanced every frame while a group moves so that the layout follows.
    pub tick: RwSignal<u64, LocalStorage>,
    /// Height in CSS pixels that the groups shared at the last layout.
    pub available: RwSignal<f32, LocalStorage>,
    /// Scroll container of each top-level group. The containers follow the order of [`GROUPS`].
    pub ports: [NodeRef; 4],
    pub renaming: RwSignal<Option<Renaming>, LocalStorage>,
    /// Name typed while renaming.
    pub draft: RwSignal<String, LocalStorage>,
    key: StoredValue<Option<Key>, LocalStorage>,
    generation: StoredValue<u64, LocalStorage>,
    wanted: StoredValue<Option<Wanted>, LocalStorage>,
    running: StoredValue<bool, LocalStorage>,
    /// Image and filter of the rows last published. A change to either one scrolls the lists back
    /// to the top.
    published: StoredValue<Option<(String, String)>, LocalStorage>,
}

impl Inventory {
    /// Creates the Inventory of panel `id`.
    ///
    /// Its rows are rebuilt when the program of `bound`, its knowledge, or the filter changes. The
    /// rebuilds run as long as the current owner lives.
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

    /// Builds the requested rows on a worker one rebuild at a time and publishes only the latest.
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
                // Rejected rows can number in the hundreds of thousands, so `retire` frees them off
                // the UI thread.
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

    /// Returns `true` if a filter is applied.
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

    /// Returns the same set as `active_collapsed` without tracking. Listeners use it.
    pub fn active_collapsed_untracked(self) -> RwSignal<BTreeSet<Category>, LocalStorage> {
        if self.query.with_untracked(|q| !q.trim().is_empty()) {
            self.filtered_collapsed
        } else {
            self.collapsed
        }
    }

    /// Opens or closes `category` with an animation.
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

    /// Opens every group and subgroup if `open` is true, and closes them otherwise.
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

    /// Returns whether `category` is collapsed.
    ///
    /// While the group animates, the second value is `Some` with the openness of the group. The
    /// openness is a value from 0 to 1 that changes every frame.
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

    /// Removes the motions that have finished. Returns `true` if any motion is still running.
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

    /// Scrolls the list of Symbols so that the header of `category` is at its top.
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
        // The offset depends on the new length of the list. A list too long for its container maps
        // its scroll range onto the rows, so the window computes the offset.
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
