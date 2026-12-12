//! Toasts in the window that they concern.
//!
//! Kirin shows each toast in the window that it concerns.

use zgui::prelude::*;
use zgui_ui::toast::{Toast, ToastQueue};

use super::Tone;

/// Router that sends toasts to the windows they concern.
///
/// Each window registers its toast queue under its zgui window ID. Toasts without a window go to
/// the window that registered last.
#[derive(Copy, Clone)]
pub struct Toasts {
    queues: StoredValue<Vec<(WindowId, ToastQueue)>, LocalStorage>,
}

impl Toasts {
    pub fn new() -> Self {
        Self {
            queues: StoredValue::new_local(Vec::new()),
        }
    }

    /// Registers the toast queue of the current window for as long as the current owner lives.
    ///
    /// Call it inside the `Toaster` of the window.
    pub fn register(self) {
        let (Some(queue), Some(window)) = (zgui_ui::toast::use_toaster(), try_use_window()) else {
            return;
        };
        let id = window.id();
        self.queues.update_value(|q| {
            q.retain(|(own, _)| *own != id);
            q.push((id, queue));
        });
        on_cleanup_local(move || {
            self.queues
                .try_update_value(|q| q.retain(|(own, _)| *own != id));
        });
    }

    /// Shows `message` in `window`. If `window` is `None`, shows it in the window that registered
    /// last.
    ///
    /// Warnings and errors are also logged.
    pub fn show(self, window: Option<WindowId>, tone: Tone, message: impl Into<String>) {
        let message = message.into();
        match tone {
            Tone::Error => log::error!(target: "kirin::ui", "{message}"),
            Tone::Warning => log::warn!(target: "kirin::ui", "{message}"),
            _ => {}
        }
        let queue = self.queues.with_value(|q| {
            window
                .and_then(|w| q.iter().find(|(own, _)| *own == w))
                .or_else(|| q.last())
                .map(|(_, queue)| *queue)
        });
        if let Some(queue) = queue {
            queue.push(Toast::new(message).kind(tone.toast_kind()));
        }
    }
}

impl Default for Toasts {
    fn default() -> Self {
        Self::new()
    }
}
