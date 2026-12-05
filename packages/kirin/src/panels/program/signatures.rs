//! Formatting of saved function prototypes for the listing.
//!
//! Requests are coalesced so that each program panel runs at most one formatting worker.

use super::ProgramPanel;
use gpui_kit::*;
use kirin_app::knowledge::{Knowledge, signatures::DeclarationRequest};
use std::{collections::BTreeMap, sync::Arc};

type Key = (String, String, u64, u64);
type Declarations = Arc<BTreeMap<u64, String>>;

#[derive(Default)]
pub(super) struct Cache {
    requested: Option<Key>,
    ready: Option<(Key, Declarations)>,
    running: Option<(Key, DeclarationRequest, Task<()>)>,
}

impl Drop for Cache {
    fn drop(&mut self) {
        if let Some((_, ready)) = self.ready.take() {
            crate::retire::retire([ready as _]);
        }
        if let Some((_, cancellation, _)) = &self.running {
            cancellation.cancel();
        }
    }
}

impl ProgramPanel {
    pub(super) fn saved_signatures(
        &mut self,
        knowledge: Option<&Arc<Knowledge>>,
        cx: &mut Context<Self>,
    ) -> Declarations {
        let key = knowledge.map(|k| {
            (
                self.view.program.image.clone(),
                self.view.program.address_space.clone(),
                self.view.program.revision,
                k.revision(),
            )
        });
        let cache = &mut self.saved_signatures;
        cache.requested = key.clone();

        if let Some((running, cancellation, _)) = &cache.running
            && Some(running) != key.as_ref()
        {
            cancellation.cancel();
        }
        let (Some(key), Some(knowledge)) = (key, knowledge) else {
            return Default::default();
        };

        if let Some((ready, declarations)) = &cache.ready
            && *ready == key
        {
            return declarations.clone();
        }
        if cache.running.is_none() {
            let program = self.view.program.clone();
            let knowledge = knowledge.clone();
            let cancellation = DeclarationRequest::default();
            let request = cancellation.clone();
            let work = cx
                .background_executor()
                .spawn(async move { request.run(&knowledge, &program).map(Arc::new) });
            let requested = key.clone();
            let task = cx.spawn(async move |this, cx| {
                let result = work.await;
                let _ = this.update(cx, |this, cx| {
                    let cache = &mut this.saved_signatures;
                    cache.running = None;

                    if let Some(result) = result {
                        if cache.requested.as_ref() == Some(&requested) {
                            if let Some((_, old)) = cache.ready.replace((requested, result)) {
                                crate::retire::retire([old as _]);
                            }
                        } else {
                            crate::retire::retire([result as _]);
                        }
                    }

                    // A superseding edit starts its worker on the next render.
                    cx.notify();
                });
            });
            cache.running = Some((key, cancellation, task));
        }
        Default::default()
    }
}
