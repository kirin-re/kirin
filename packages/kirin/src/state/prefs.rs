//! Application preferences shared by every window.
//!
//! Every window reads the application preferences from the same signal, and each change is saved in
//! the background.

use std::sync::Arc;

use kirin_app::preferences::{self, Preferences};
use kirin_app::session::Writer;
use zgui::prelude::*;

/// Application preferences that every window reads.
#[derive(Copy, Clone)]
pub struct Prefs {
    pub values: RwSignal<Preferences, LocalStorage>,
    /// Reason why the preferences could not be read or saved. The Preferences window shows it.
    pub error: RwSignal<Option<String>, LocalStorage>,
    /// Writer that saves the preferences file in the background. A save is dropped if a newer edit
    /// replaces it.
    writer: StoredValue<Arc<Writer>, LocalStorage>,
}

impl Prefs {
    /// Reads `preferences.json` and applies the settings that act outside the interface (e.g.
    /// engine memory limits).
    pub fn load() -> Self {
        let (values, error) = match preferences::load() {
            Ok(values) => (values, None),
            Err(error) => (Preferences::default(), Some(error)),
        };
        preferences::apply(&values);
        Self {
            values: RwSignal::new_local(values),
            error: RwSignal::new_local(error),
            writer: StoredValue::new_local(Arc::new(Writer::new(preferences::path()))),
        }
    }

    /// Applies `change` to the preferences and then applies and saves them.
    pub fn edit(self, change: impl FnOnce(&mut Preferences)) {
        self.values.update(change);
        let values = self.values.get_untracked();
        preferences::apply(&values);
        let writer = self.writer.get_value();
        let generation = writer.request();
        let error = self.error;
        spawn_local(async move {
            let result = background(async move { writer.write(generation, &values) }).await;
            if !matches!(result, Ok(false)) {
                error.set(
                    result
                        .err()
                        .map(|e| format!("Preferences could not be saved: {e}")),
                );
            }
        });
    }
}
