//! Computes and caches the content width of the linear listing off the UI thread.

use super::ProgramPanel;
use gpui_kit::*;
use kirin_app::program_view::linear::WidthRequest;

// Allocation identity distinguishes equal revisions from different snapshots.
// Weak anchors keep allocations reserved while their keys are cached.
type Key = (usize, usize, Option<u64>, bool);
type Anchors = (
    std::sync::Weak<kirin_core::program::Program>,
    std::sync::Weak<kirin_core::program::Listing>,
);

#[derive(Default)]
pub(crate) struct WidthCache {
    requested: Option<Key>,
    ready: Option<Key>,
    anchors: Option<Anchors>,
    running: Option<(Key, WidthRequest, Task<()>)>,
}
impl WidthCache {
    pub(crate) fn ready(&self) -> bool {
        self.requested.is_some() && self.ready == self.requested
    }
}
impl Drop for WidthCache {
    fn drop(&mut self) {
        if let Some((_, request, _)) = &self.running {
            request.cancel();
        }
    }
}

impl ProgramPanel {
    pub(super) fn linear_width(&mut self, cx: &mut Context<Self>) -> f32 {
        let knowledge = crate::project::knowledge::snapshot(&self.view.program.image, cx);
        let preferences = crate::windows::preferences::values(cx);
        let key = (
            std::sync::Arc::as_ptr(&self.view.program) as usize,
            std::sync::Arc::as_ptr(&self.view.listing) as usize,
            knowledge.as_ref().map(|k| k.revision()),
            preferences.linear_comments,
        );
        self.linear_width_cache.requested = Some(key);

        if let Some((running, request, _)) = &self.linear_width_cache.running
            && *running != key
        {
            request.cancel();
        }
        if !self.linear_width_cache.ready() && self.linear_width_cache.running.is_none() {
            let program = self.view.program.clone();
            let listing = self.view.listing.clone();
            let anchors = (
                std::sync::Arc::downgrade(&program),
                std::sync::Arc::downgrade(&listing),
            );
            let request = WidthRequest::default();
            let worker = request.clone();
            let job = cx
                .background_executor()
                .spawn(async move { worker.run(&program, &listing, knowledge.as_deref(), key.3) });
            let task = cx.spawn(async move |this, cx| {
                let hint = job.await;
                let _ = this.update(cx, |this, cx| {
                    this.linear_width_cache.running = None;

                    if this.linear_width_cache.requested == Some(key)
                        && let Some(hint) = hint
                    {
                        this.linear_width_hint = hint;
                        this.linear_width_cache.ready = Some(key);
                        this.linear_width_cache.anchors = Some(anchors);
                    }

                    // The next render starts only the latest requested scan.
                    cx.notify();
                });
            });
            self.linear_width_cache.running = Some((key, request, task));
        }
        use gpui_kit::component::ActiveTheme;
        let cell = f32::from(cx.theme().font_size) * 0.875 * 0.65;
        let address = if self.linear_width_hint.wide_addresses {
            128.
        } else {
            72.
        };
        let normal = address
            + 56.
            + if preferences.linear_bytes {
                super::BYTE_PREVIEW_WIDTH + 6.
            } else {
                0.
            }
            + self.linear_width_hint.text_columns as f32 * cell;
        let width = if self.linear_width_hint.raw_rows {
            normal.max(address + 56. + 368. + 48. * cell)
        } else {
            normal
        };
        width * self.linear_scale()
    }
}
