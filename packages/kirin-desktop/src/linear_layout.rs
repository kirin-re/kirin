//! Cache listing extents off the UI thread; row virtualization remains unchanged.
use crate::program_panel::ProgramPanel;
use gpui_kit::*;

impl ProgramPanel {
    pub(super) fn linear_width(&mut self, cx: &mut Context<Self>) -> f32 {
        let knowledge = crate::knowledge_ui::snapshot(&self.view.program.image, cx);
        let preferences = crate::preferences_ui::values(cx);
        let key = (
            self.view.program.revision,
            knowledge.as_ref().map(|k| k.revision()),
            preferences.linear_comments,
        );
        if self.linear_width_key != Some(key) {
            self.linear_width_key = Some(key);
            let program = self.view.program.clone();
            let listing = self.view.listing.clone();
            let job = cx.background_executor().spawn(async move {
                kirin_application::linear::width_hint(
                    &program,
                    &listing,
                    knowledge.as_deref(),
                    key.2,
                )
            });
            self.linear_width_task = Some(cx.spawn(async move |this, cx| {
                let hint = job.await;
                let _ = this.update(cx, |this, cx| {
                    if this.linear_width_key != Some(key) {
                        return;
                    }
                    this.linear_width_hint = hint;
                    this.linear_width_task = None;
                    cx.notify();
                });
            }));
        }
        use gpui_kit::component::ActiveTheme;
        let cell = f32::from(cx.theme().font_size) * 0.875 * 0.65;
        let address = if self
            .view
            .program
            .regions
            .iter()
            .any(|r| r.end().unwrap_or(r.start) > u32::MAX as u64)
        {
            128.
        } else {
            72.
        };
        let normal = address
            + 56.
            + if preferences.linear_bytes {
                crate::program_panel::BYTE_PREVIEW_WIDTH + 6.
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
