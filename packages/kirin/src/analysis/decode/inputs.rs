//! Prepares the inputs of the decoding scheduler on a worker.
//!
//! Each image has its own `Cache`. Inputs are matched by the identity of their baseline and
//! knowledge. An unchanged state is therefore detected without comparing contents.

use std::sync::Arc;

use kirin_app::analysis::decode::inputs::Prepared;
use zgui::prelude::*;

use super::Decode;

/// Scheduler inputs of one image, cached so that an unchanged state needs no new preparation.
#[derive(Default)]
pub(super) struct Cache {
    ready: Option<Arc<Prepared>>,
    /// The id of the preparation that runs on a worker.
    pending: Option<u64>,
    /// If true, the session has reconciled `ready` with the project's knowledge.
    pub reconciled: bool,
}

impl Drop for Cache {
    fn drop(&mut self) {
        if let Some(ready) = self.ready.take() {
            crate::state::retire::retire([ready as _]);
        }
    }
}

impl Decode {
    /// Returns the prepared inputs of `image` if they match its current baseline and knowledge.
    ///
    /// The read is untracked.
    pub(super) fn current_inputs(self, image: &str) -> Option<Arc<Prepared>> {
        let ready = self
            .states
            .with_value(|s| s.get(image)?.inputs.ready.clone())?;
        let hub = self.hub;
        let baseline = hub
            .baselines
            .with_untracked(|b| b.get(image).map(|b| b.view.program.clone()))?;
        let document = hub
            .projects
            .with_untracked(|p| p.get(image).and_then(|s| s.document.clone()))?;
        ready.matches(&baseline, &document).then_some(ready)
    }

    /// Returns the current inputs of `image`.
    ///
    /// Otherwise returns `None`, after starting a preparation on a worker unless one already runs.
    /// The driver wakes when the new inputs arrive.
    pub(super) fn request_inputs(self, image: &str) -> Option<Arc<Prepared>> {
        if let Some(ready) = self.current_inputs(image) {
            return Some(ready);
        }
        let pending = self
            .states
            .with_value(|s| s.get(image).map(|s| s.inputs.pending.is_some()))?;
        if pending {
            return None;
        }
        let hub = self.hub;
        let baseline = hub
            .baselines
            .with_untracked(|b| b.get(image).map(|b| b.view.program.clone()))?;
        let document = hub
            .projects
            .with_untracked(|p| p.get(image).and_then(|s| s.document.clone()))?;
        let id = kirin_app::identity::allocate();
        let image = image.to_owned();
        self.states.update_value(|s| {
            if let Some(state) = s.get_mut(&image) {
                state.inputs.pending = Some(id);
            }
        });
        crate::state::tasks::run(async move {
            let result = zgui::reactive::blocking(move || {
                let result = Arc::new(Prepared::new(baseline, document));
                crate::state::retire::retire([result.clone() as _]);
                result
            })
            .await;
            let baseline = hub
                .baselines
                .with_untracked(|b| b.get(&image).map(|b| b.view.program.clone()));
            let document = hub
                .projects
                .with_untracked(|p| p.get(&image).and_then(|s| s.document.clone()));
            let current = baseline
                .zip(document)
                .is_some_and(|(baseline, document)| result.matches(&baseline, &document));
            let mut retired = None;
            self.states.update_value(|s| {
                let Some(state) = s.get_mut(&image) else {
                    return;
                };
                if state.inputs.pending != Some(id) {
                    return;
                }
                state.inputs.pending = None;
                if current {
                    retired = state.inputs.ready.replace(result);
                    state.inputs.reconciled = false;
                }
            });
            if let Some(old) = retired {
                crate::state::retire::retire([old as _]);
            }
            self.wake();
        });
        None
    }
}
