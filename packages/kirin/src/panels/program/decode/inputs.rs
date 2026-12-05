//! Preparation of decode scheduler inputs, with at most one worker per image.
//!
//! Frames where nothing changed only compare snapshot identities.

use crate::panel_hub;
use gpui_kit::*;
use kirin_app::analysis::decode::inputs::Prepared;
use std::sync::Arc;

#[derive(Default)]
pub(super) struct Cache {
    ready: Option<Arc<Prepared>>,
    pending: Option<u64>,
    pub reconciled: bool,
}
impl Drop for Cache {
    fn drop(&mut self) {
        if let Some(ready) = self.ready.take() {
            crate::retire::retire([ready as _]);
        }
    }
}

pub(super) fn current(hub: &panel_hub::PanelHub, image: &str) -> Option<Arc<Prepared>> {
    let ready = hub.analysis.get(image)?.inputs.ready.as_ref()?;
    let baseline = &hub.expanded.get(image)?.0.program;
    let document = hub.knowledge.get(image)?.document.as_ref()?;
    ready.matches(baseline, document).then(|| ready.clone())
}

pub(super) fn request(image: &str, cx: &mut App) -> Option<Arc<Prepared>> {
    let entity = panel_hub::hub(cx);
    let hub = entity.read(cx);

    if let Some(ready) = current(hub, image) {
        return Some(ready);
    }
    let state = hub.analysis.get(image)?;

    if state.inputs.pending.is_some() {
        return None;
    }
    let baseline = hub.expanded.get(image)?.0.program.clone();
    let document = hub.knowledge.get(image)?.document.clone()?;
    let id = kirin_app::identity::allocate();
    let image = image.to_owned();
    entity.update(cx, |hub, _| {
        hub.analysis.get_mut(&image).unwrap().inputs.pending = Some(id)
    });
    let work = cx.background_executor().spawn(async move {
        let result = Arc::new(Prepared::new(baseline, document));
        crate::retire::retire([result.clone() as _]);
        result
    });
    cx.spawn(async move |cx| {
        let result = work.await;
        entity.update(cx, |hub, cx| {
            let current = hub
                .expanded
                .get(&image)
                .zip(hub.knowledge.get(&image).and_then(|s| s.document.as_ref()))
                .is_some_and(|((baseline, _), document)| {
                    result.matches(&baseline.program, document)
                });
            let Some(state) = hub.analysis.get_mut(&image) else {
                return;
            };

            if state.inputs.pending != Some(id) {
                return;
            }
            state.inputs.pending = None;

            if current {
                if let Some(old) = state.inputs.ready.replace(result) {
                    crate::retire::retire([old as _]);
                }
                state.inputs.reconciled = false;
            }
            cx.notify();
        });
    })
    .detach();
    None
}
