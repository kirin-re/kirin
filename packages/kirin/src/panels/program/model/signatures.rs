//! Function heading prototypes.
//!
//! Kirin formats the saved prototypes that function headings show.
//!
//! Each view formats them again on a worker whenever its program or the knowledge of its image
//! changes.

use crate::state::App;
use std::sync::Arc;

use kirin_app::knowledge::signatures::DeclarationRequest;
use zgui::prelude::*;
use zgui::reactive::RenderEffect;

use super::ProgramModel;

pub(super) fn start(model: ProgramModel) {
    let app = App::get();
    // Program and knowledge revision for which the headings are formatted.
    let key = Memo::new(move |_| {
        let program = model.program.get();
        let knowledge = app.hub.knowledge(&program.image)?;
        Some((
            program.image.clone(),
            program.address_space.clone(),
            program.revision,
            knowledge.revision(),
        ))
    });
    let running = StoredValue::new_local(None::<DeclarationRequest>);
    let effect = RenderEffect::new(move |_| {
        let requested = key.get();
        if let Some(request) = running.get_value() {
            request.cancel();
        }
        let Some(requested) = requested else {
            return;
        };
        let program = model.program_untracked();
        let Some(knowledge) = crate::project::knowledge::snapshot(&program.image) else {
            return;
        };
        let request = DeclarationRequest::default();
        running.set_value(Some(request.clone()));
        zgui::reactive::spawn_detached(async move {
            let result = blocking(move || request.run(&knowledge, &program)).await;
            let current = key.try_get_untracked().flatten().as_ref() == Some(&requested);
            match result {
                Some(declarations) if current => {
                    let old = model
                        .saved_signatures
                        .try_update(|s| std::mem::replace(s, Arc::new(declarations)));
                    crate::state::retire::one(old);
                }
                other => crate::state::retire::one(other),
            }
        });
    });
    on_cleanup_local(move || {
        if let Some(request) = running.try_get_value().flatten() {
            request.cancel();
        }
        drop(effect);
    });
}
