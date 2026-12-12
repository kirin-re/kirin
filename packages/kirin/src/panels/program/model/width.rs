//! Listing width estimate.
//!
//! For each snapshot, a worker estimates the width of the listing content. A new snapshot cancels
//! the request for the previous one.

use crate::state::App;
use std::sync::Arc;

use crate::state::reactive::Shared;
use kirin_app::program_view::linear::text::{WidthHint, WidthRequest};
use zgui::prelude::*;
use zgui::reactive::RenderEffect;

use super::ProgramModel;

/// Estimated width of the listing content.
#[derive(Copy, Clone, Default)]
pub struct Width {
    /// Facts about the width of the listing, as the worker measured them.
    pub hint: WidthHint,
    /// If true, `hint` was estimated for the current snapshot.
    pub ready: bool,
}

/// Width of one character of the monospaced listing text in CSS pixels at 100 % zoom.
pub const CELL: f32 = 12.5 * 0.6;

impl Width {
    /// Returns the width of the content in CSS pixels at `zoom`. `bytes` and `arrows` are true if
    /// the listing shows those columns.
    pub fn pixels(&self, zoom: f32, bytes: bool, arrows: bool) -> f32 {
        let address = if self.hint.wide_addresses {
            128.0
        } else {
            72.0
        };
        let normal = address
            + 56.0
            + if bytes {
                crate::panels::program::linear::content::BYTE_PREVIEW_WIDTH + 6.0
            } else {
                0.0
            }
            + self.hint.text_columns as f32 * CELL;
        let width = if self.hint.raw_rows {
            normal.max(address + 56.0 + 368.0 + 48.0 * CELL)
        } else {
            normal
        };
        let gutter = if arrows {
            crate::panels::program::linear::arrows::WIDTH + 8.0
        } else {
            0.0
        };
        (width + gutter) * zoom
    }
}

pub(super) fn start(model: ProgramModel) {
    let app = App::get();
    let key = Memo::new(move |_| {
        let program = model.program.get();
        let knowledge = app.hub.knowledge(&program.image).map(|k| k.revision());
        let comments = app.prefs.values.with(|p| p.linear_comments);
        (
            program,
            Shared::new(Arc::clone(&model.listing.get().0)),
            knowledge,
            comments,
        )
    });
    let running = StoredValue::new_local(None::<WidthRequest>);
    let effect = RenderEffect::new(move |_| {
        let requested = key.get();
        if let Some(request) = running.get_value() {
            request.cancel();
        }
        model.width.update(|w| w.ready = false);
        let (program, listing, _, comments) = requested.clone();
        let knowledge = crate::project::knowledge::snapshot(&program.image);
        let request = WidthRequest::default();
        running.set_value(Some(request.clone()));
        zgui::reactive::spawn_detached(async move {
            let hint =
                blocking(move || request.run(&program, &listing, knowledge.as_deref(), comments))
                    .await;
            if key.try_get_untracked().as_ref() == Some(&requested)
                && let Some(hint) = hint
            {
                model.width.set(Width { hint, ready: true });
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
