//! Publishes code and data classification changes from the program panel.

use crate::{panel_hub, panels::program::ProgramPanel, project::knowledge};
use gpui_kit::*;
use kirin_app::classification::{ClassificationRequest, Prepared};
use std::sync::Arc;

/// State of the background classification run of a program panel.
#[derive(Default)]
pub struct State {
    key: Option<(u64, u64)>,
    revision: u64,
    pub running: bool,
    pending: Option<(u64, (u64, u64), ClassificationRequest)>,
    result: Option<Arc<Prepared>>,
}
impl Drop for State {
    fn drop(&mut self) {
        self.cancel();
    }
}
impl State {
    /// Cancels the pending classification run.
    pub fn cancel(&self) {
        if let Some((_, _, request)) = &self.pending {
            request.cancel();
        }
    }

    fn owns_request(&self, id: u64) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|(current, _, _)| *current == id)
    }
}

impl ProgramPanel {
    fn publish_classification(
        &mut self,
        mut view: kirin_app::program_view::ProgramView,
        notes: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        view.restore_navigation(self.snapshot());
        crate::retire::retire(crate::retire::parts(std::mem::replace(
            &mut self.view,
            view,
        )));
        self.record_decode_notes(notes);
        self.restore_scroll();
        cx.notify();
    }

    pub(super) fn refresh_classification(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let hub = panel_hub::hub(cx);
        let image = self.view.program.image.clone();
        let Some(document) = knowledge::snapshot(&image, cx) else {
            return false;
        };
        let baseline = hub.read(cx).expanded[&image].0.program.clone();
        let key = (baseline.revision, document.revision());
        let state = hub.read(cx).classifications.get(&image);

        if let Some(state) = state {
            if state.running {
                if let Some((_, pending_key, request)) = &state.pending
                    && *pending_key != key
                {
                    request.cancel();
                }
                return false;
            }
            if state.key == Some(key) {
                if let Some(prepared) = &state.result {
                    if !Arc::ptr_eq(&prepared.view.program, &self.view.program) {
                        if self.classification_projection_running {
                            return false;
                        }
                        let mut view = prepared.view.clone();

                        if self.view.expanded_padding.is_empty()
                            && self.view.collapsed_arrays.is_empty()
                        {
                            self.publish_classification(view, prepared.notes.clone(), cx);
                        } else {
                            self.classification_projection_running = true;
                            let previous = self.view.clone();
                            let source_listing = Arc::downgrade(&previous.listing);
                            let expected = Arc::downgrade(prepared);
                            let notes = prepared.notes.clone();
                            let work = cx.background_executor().spawn(async move {
                                view.keep_padding(&previous);

                                // Even an abandoned result must be freed off the GUI thread.
                                crate::retire::retire(crate::retire::parts(view.clone()));
                                view
                            });
                            cx.spawn(async move |this, cx| {
                                let view = work.await;
                                let _ = this.update(cx, |this, cx| {
                                    this.classification_projection_running = false;
                                    let state = hub.read(cx).classifications.get(&image);
                                    let current =
                                        state.is_some_and(|state| {
                                            !state.running
                                                && state.key == Some(key)
                                                && state.result.as_ref().is_some_and(|result| {
                                                    expected.ptr_eq(&Arc::downgrade(result))
                                                })
                                        }) && hub.read(cx).expanded.get(&image).is_some_and(
                                            |(view, _)| view.program.revision == key.0,
                                        ) && knowledge::snapshot(&image, cx)
                                            .is_some_and(|knowledge| knowledge.revision() == key.1)
                                            && source_listing
                                                .ptr_eq(&Arc::downgrade(&this.view.listing));
                                    if current {
                                        this.publish_classification(view, notes, cx);
                                    }

                                    // Rejected results retry against the latest state on render.
                                    cx.notify();
                                });
                            })
                            .detach();
                            return false;
                        }
                    }
                    return true;
                }
                return false;
            }
        }
        let request = ClassificationRequest::default();
        let request_id = kirin_app::identity::allocate();
        let revision = hub.update(cx, |hub, cx| {
            let state = hub.classifications.entry(image.clone()).or_default();
            state.running = true;
            state.pending = Some((request_id, key, request.clone()));
            cx.notify();
            state.revision.max(key.0).checked_add(1)
        });
        let source = self.source().cloned();
        let (baseline_view, initial_notes) = hub.read(cx).expanded[&image].clone();
        let previous = hub.read(cx).classifications[&image].result.clone();
        let work = cx.background_executor().spawn(async move {
            request.prepare(
                source.as_deref(),
                &baseline_view,
                initial_notes.as_ref().clone(),
                &document,
                previous.as_ref(),
                revision,
            )
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            hub.update(cx, |hub, cx| {
                let baseline_revision = hub
                    .expanded
                    .get(&image)
                    .map(|(view, _)| view.program.revision);
                let knowledge_revision = hub
                    .knowledge
                    .get(&image)
                    .and_then(|s| s.document.as_ref())
                    .map(|d| d.revision());
                // A closed and reopened image may have the same revisions.
                // Only the state that started this request may publish it.
                let current = hub
                    .classifications
                    .get(&image)
                    .is_some_and(|state| state.owns_request(request_id));
                if !current {
                    cx.background_executor()
                        .spawn(async move { drop(result) })
                        .detach();
                    return;
                }
                let state = hub.classifications.get_mut(&image).unwrap();
                state.running = false;
                state.pending = None;

                if baseline_revision != Some(key.0) || knowledge_revision != Some(key.1) {
                    // Rejected results can be as large as published ones, so they are
                    // dropped off the GUI thread.
                    cx.background_executor()
                        .spawn(async move { drop(result) })
                        .detach();
                    cx.notify();
                    return;
                }
                state.key = Some(key);

                match result {
                    Ok(result) => {
                        state.revision = state.revision.max(result.view.program.revision);

                        for context in hub
                            .contexts
                            .values_mut()
                            .filter(|context| context.program.image == image)
                        {
                            crate::retire::retire([
                                std::mem::replace(&mut context.program, result.view.program.clone())
                                    as _,
                                std::mem::replace(
                                    &mut context.references,
                                    result.view.references.clone(),
                                ) as _,
                            ]);
                        }
                        if let Some(old) = state.result.replace(result) {
                            crate::retire::retire([old as _]);
                        }
                    }
                    Err(error) => {
                        if let Some(old) = state.result.take() {
                            crate::retire::retire([old as _]);
                        }
                        if let Some(panel) = this.upgrade() {
                            panel.update(cx, |panel, cx| panel.record_decode_error(0, error, cx));
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        false
    }
}

#[cfg(test)]
mod tests {
    use super::State;
    #[test]
    fn reopening_at_the_same_revisions_does_not_own_the_previous_request() {
        let key = (7, 12);
        let old_id = kirin_app::identity::allocate();
        let new_id = kirin_app::identity::allocate();
        let mut state = State::default();
        state.pending = Some((new_id, key, Default::default()));
        assert!(!state.owns_request(old_id));
        assert!(state.owns_request(new_id));
        state.pending = None;
        assert!(!state.owns_request(new_id));
    }

    #[test]
    fn removing_classification_state_cancels_its_worker() {
        let program = kirin_core::program::sample();
        let path = std::env::temp_dir().join(format!(
            "kirin-classification-cancel-{}-{}.kirin",
            std::process::id(),
            kirin_app::identity::allocate()
        ));
        let document =
            kirin_app::knowledge::Knowledge::load_at(&program, None, path.clone()).unwrap();
        let request = kirin_app::classification::ClassificationRequest::default();
        let mut state = State::default();
        state.pending = Some((1, (0, 0), request.clone()));
        drop(state);
        assert_eq!(
            request.run(None, &program, &document).unwrap_err(),
            "Classification cancelled"
        );
        let _ = std::fs::remove_file(path);
    }
}
