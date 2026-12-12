//! Publishing the state of a program view and following newer baselines.
//!
//! The published state is the context of the view for companion panels, the window that contains
//! the view, and whether the view is the active one.

use crate::state::App;
use std::sync::Arc;

use kirin_app::navigation::Presentation;
use kirin_core::note::Note;
use zgui::prelude::*;
use zgui::reactive::RenderEffect;

use super::ProgramModel;

impl ProgramModel {
    /// Publishes the context of the view.
    ///
    /// If `active` is true, the view also becomes the active program view of its window and takes
    /// ownership of the shared selection.
    pub fn publish(self, active: bool) {
        self.publish_context(active, active);
    }

    /// Publishes the context of the view to the hub.
    ///
    /// If `active` is true, the view also becomes the active program view of its window. If
    /// `claim_selection` is true, the view also becomes the owner of the shared selection.
    pub(crate) fn publish_context(self, active: bool, claim_selection: bool) {
        // Nothing is published until the dock has placed the view in a window.
        let Some(window) = self.window.get_untracked() else {
            return;
        };
        let hub = App::get().hub;
        let id = self.id;
        let context = self.context();
        let changed = hub.contexts.with_untracked(|contexts| {
            contexts.get(&id).is_none_or(|old| {
                old.selection != context.selection
                    || !Arc::ptr_eq(&old.program, &context.program)
                    || !Arc::ptr_eq(&old.references, &context.references)
            })
        });
        if changed {
            hub.contexts.update(|contexts| {
                if let Some(old) = contexts.insert(id, context) {
                    crate::state::retire::one(old);
                }
            });
        }
        let registered = hub.sources.with_untracked(|sources| {
            sources.programs.get(&id) == Some(&window)
                && sources.last_active.contains_key(&window)
                && (!active || sources.last_active.get(&window) == Some(&id))
        });
        if !registered {
            hub.sources.update(|sources| {
                sources.programs.insert(id, window);
                if active || !sources.last_active.contains_key(&window) {
                    sources.activate_program(id);
                }
            });
        }
        if claim_selection {
            hub.selection_owners.update_value(|owners| {
                owners.insert(id, id);
            });
        }
    }
}

/// Keeps the published context of the view current and follows newer baselines of its program.
///
/// The effects end when the reactive owner of the panel is disposed, which closes the view.
pub(super) fn start(model: ProgramModel) {
    // The context follows the program, its references, and its selection.
    let context = RenderEffect::new(move |_| {
        model.window.track();
        model.program.track();
        model.references.track();
        model.selection.track();
        model.publish_context(false, false);
    });
    // Once the view is placed, its program is passed to the project and to background decoding.
    let placed = RenderEffect::new(move |done: Option<bool>| {
        if done == Some(true) {
            return true;
        }
        let Some(window) = model.window.get() else {
            return false;
        };
        let (view, notes, source) = (
            model.view.get_untracked(),
            model.notes.with_untracked(|n| n.list().to_vec()),
            model.source.get_untracked(),
        );
        crate::project::knowledge::ensure(Arc::clone(&view.program), source.clone(), window);
        crate::analysis::decode::adopt(&view, &notes, source);
        true
    });
    let app = App::get();
    let image = model.image();
    // Background decoding publishes notes for the image, which the view merges in.
    let notes = {
        let image = image.clone();
        RenderEffect::new(move |_| {
            if let Some(notes) = app
                .hub
                .baselines
                .with(|b| b.get(&image).map(|b| Arc::clone(&b.notes)))
            {
                model.notes.update(|n| {
                    n.merge_shared(&notes);
                });
            }
        })
    };
    {
        crate::analysis::classification::on_failed(image.clone(), move |error| {
            model.notes.update(|n| {
                n.extend([Note::ClassificationFailed {
                    reason: error.to_owned(),
                }]);
            });
        });
    }
    // A newer program from background decoding or a classification replaces the program of the
    // view. Projections run one at a time, and a newer result is projected once the running one
    // finishes.
    let projecting = StoredValue::new_local(false);
    let landed = RwSignal::new_local(0u64);
    let follow = {
        let image = image.clone();
        RenderEffect::new(move |_| {
            landed.track();
            model.program.track();
            let Some(prepared) = crate::analysis::classification::current(&image) else {
                return;
            };
            if Arc::ptr_eq(&prepared.view.program, &model.program.get_untracked().0)
                || projecting.get_value()
            {
                return;
            }
            projecting.set_value(true);
            let previous = model.view.get_untracked();
            let listing = Arc::downgrade(&previous.listing);
            let still_current = move || {
                model
                    .view
                    .try_with_untracked(|v| listing.ptr_eq(&Arc::downgrade(&v.listing)))
                    == Some(true)
            };
            zgui::reactive::spawn_detached(async move {
                let notes = prepared.notes.clone();
                let view =
                    crate::analysis::classification::project(previous, prepared, still_current)
                        .await;
                if projecting.try_set_value(false).is_some() {
                    // The view closed in the meantime.
                    crate::state::retire::one(view);
                    return;
                }
                if let Some(mut view) = view {
                    view.restore_navigation(model.snapshot());
                    replace(model, view);
                    model.notes.update(|n| {
                        n.extend(notes);
                    });
                }
                landed.update(|n| *n += 1);
            });
        })
    };
    // This runs when the view closes and removes the view from the workspace.
    let (hub, id) = (App::get().hub, model.id);
    on_cleanup_local(move || {
        hub.sources.update(|sources| sources.close(id));
        hub.selection_owners.update_value(|owners| {
            owners.remove(&id);
        });
        hub.contexts.update(|contexts| {
            if let Some(old) = contexts.remove(&id) {
                crate::state::retire::one(old);
            }
        });
        crate::analysis::decode::cancel_unused(&image);
        drop(context);
        drop(placed);
        drop(notes);
        drop(follow);
    });
}

fn replace(model: ProgramModel, view: kirin_app::program_view::ProgramView) {
    let graph = view.navigation.current.presentation == Presentation::Graph;
    let mut old = None;
    model
        .view
        .update(|v| old = Some(std::mem::replace(v, view)));
    crate::state::retire::one(old);
    if !graph {
        model.restore_scroll();
    }
}
